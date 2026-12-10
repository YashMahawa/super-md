package dev.supermd.studio

import dev.agichaos.reze.R
import dev.agichaos.reze.BuildConfig

import android.app.Application
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Intent
import android.content.ContentValues
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.provider.MediaStore
import androidx.core.app.NotificationCompat
import androidx.core.content.FileProvider
import androidx.core.content.pm.PackageInfoCompat
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.withContext
import org.json.JSONObject
import java.io.File
import java.net.HttpURLConnection
import java.net.URL
import java.security.MessageDigest

internal data class UpdateRelease(val version:String,val name:String,val url:String,val sums:String,val size:Long)
data class UpdateState(val status:String="",val checking:Boolean=false,val version:String?=null,val ready:Boolean=false,val automatic:Boolean=false,val checkOnOpen:Boolean=true,val publicCopy:Boolean=false)
internal data class PublicUpdateEntry(val owner:String?,val size:Long?,val pending:Boolean)

internal fun requirePublishedUpdateCopy(updatedRows:Int,entry:PublicUpdateEntry?,expectedSize:Long,packageName:String) {
    require(updatedRows>0 && entry?.owner==packageName && entry.size==expectedSize && !entry.pending) {
        "Android did not make the verified APK visible in Downloads"
    }
}

internal fun updateDownloadStatus(publicCopy:Boolean,error:String?=null):String = when {
    publicCopy -> "Verified APK ready to install. A copy is saved in Downloads → Reze."
    !error.isNullOrBlank() -> "Verified APK ready to install, but the Downloads copy failed: $error. You can retry saving it."
    else -> "Verified APK ready to install. Save a copy to Downloads, or install it from Reze's private storage."
}

internal fun stableVersion(value:String):List<Int> {
    require(Regex("v?\\d+\\.\\d+\\.\\d+").matches(value)){"Invalid stable version"}
    return value.removePrefix("v").split('.').map(String::toInt)
}
internal fun newerVersion(candidate:String,current:String):Boolean {
    // Offered updates are stable releases; the installed app may be a
    // pre-release (0.7.0-beta.3), which is older than its own stable release.
    val pre=Regex("v?(\\d+\\.\\d+\\.\\d+)-(?:alpha|beta|rc)\\.\\d+").matchEntire(current)
    val a=stableVersion(candidate);val b=stableVersion(pre?.groupValues?.get(1) ?: current)
    for(i in a.indices)if(a[i]!=b[i])return a[i]>b[i]
    return pre!=null
}
internal fun officialAsset(raw:String):String {
    val url=Uri.parse(raw)
    require(url.scheme=="https" && url.encodedAuthority=="github.com" && url.path?.startsWith("/YashMahawa/reze/releases/download/")==true && url.query==null && url.fragment==null){"Untrusted update asset"}
    return raw
}
internal fun releaseChecksum(text:String,name:String):String = text.lineSequence().mapNotNull {Regex("([a-fA-F0-9]{64})\\s+\\*?(.+)").matchEntire(it)}.firstOrNull{it.groupValues[2]==name}?.groupValues?.get(1)?.lowercase() ?: error("Release checksum is missing")

class AppUpdates internal constructor(
    private val app:Application,
    private val openConnection:(URL)->HttpURLConnection,
) {
    constructor(app:Application):this(app,{it.openConnection() as HttpURLConnection})
    private val prefs=app.getSharedPreferences("studio-updates",0)
    private val mutable=MutableStateFlow(UpdateState(automatic=prefs.getBoolean("automatic",false),checkOnOpen=prefs.getBoolean("checkOnOpen",true)))
    val state=mutable.asStateFlow()
    private var release:UpdateRelease?=null
    private var readyRelease:UpdateRelease?=null
    private var readyFile:File?=null
    private val folder get()=File(app.filesDir,"updates").apply{mkdirs()}
    private val receipt get()=File(folder,"ready.json")
    private var restored=false
    private fun hash(file:File):String {
        val digest=MessageDigest.getInstance("SHA-256")
        file.inputStream().use{input->val buffer=ByteArray(256*1024);while(true){val n=input.read(buffer);if(n<0)break;digest.update(buffer,0,n)}}
        return digest.digest().joinToString(""){"%02x".format(it)}
    }
    private fun saveReceipt(value:JSONObject) {
        if(receipt.isFile && receipt.length()<=8192) {
            val previous=runCatching{JSONObject(receipt.readText())}.getOrNull();val old=previous?.optString("version").orEmpty()
            if(Regex("\\d+\\.\\d+\\.\\d+").matches(old) && old!=value.getString("version")) {
                val archive=android.util.AtomicFile(File(folder,"download-$old.json"));val output=archive.startWrite()
                try {output.write(previous.toString().toByteArray(Charsets.UTF_8));archive.finishWrite(output)}catch(error:Exception){archive.failWrite(output);throw error}
            }
        }
        val target=android.util.AtomicFile(receipt);val output=target.startWrite()
        try {output.write(value.toString().toByteArray(Charsets.UTF_8));target.finishWrite(output)}catch(error:Exception){target.failWrite(output);throw error}
    }
    private fun publishDownload(file:File,saved:JSONObject):Boolean {
        if(Build.VERSION.SDK_INT>=29) {
            val existing=saved.optString("publicUri")
            if(existing.isNotEmpty()) {
                val uri=Uri.parse(existing)
                val complete=runCatching{app.contentResolver.query(uri,arrayOf(MediaStore.MediaColumns.SIZE,MediaStore.MediaColumns.IS_PENDING,MediaStore.MediaColumns.OWNER_PACKAGE_NAME),null,null,null)?.use{cursor->
                    if(cursor.moveToFirst() && cursor.getString(2)==app.packageName){
                        if(cursor.getLong(0)==file.length()&&cursor.getInt(1)==0)true
                        else {app.contentResolver.delete(uri,null,null);false}
                    }else false
                } ?: false}.getOrDefault(false)
                if(complete)return true
            }
            val values=ContentValues().apply{put(MediaStore.MediaColumns.DISPLAY_NAME,file.name);put(MediaStore.MediaColumns.MIME_TYPE,"application/vnd.android.package-archive");put(MediaStore.MediaColumns.RELATIVE_PATH,Environment.DIRECTORY_DOWNLOADS+"/Reze");put(MediaStore.MediaColumns.IS_PENDING,1)}
            val uri=app.contentResolver.insert(MediaStore.Downloads.getContentUri(MediaStore.VOLUME_EXTERNAL_PRIMARY),values) ?: error("Could not create Downloads entry")
            // Persist ownership before copying so interrupted downloads can be cleaned up.
            saved.put("publicUri",uri.toString());saveReceipt(saved)
            try {
                app.contentResolver.openGuardedOutputStream(uri)?.use{output->file.inputStream().use{it.copyTo(output)}} ?: error("Could not write Downloads entry")
                val updated=app.contentResolver.update(uri,ContentValues().apply{put(MediaStore.MediaColumns.IS_PENDING,0)},null,null)
                val entry=app.contentResolver.query(uri,arrayOf(MediaStore.MediaColumns.SIZE,MediaStore.MediaColumns.IS_PENDING,MediaStore.MediaColumns.OWNER_PACKAGE_NAME),null,null,null)?.use{cursor->
                    if(cursor.moveToFirst())PublicUpdateEntry(cursor.getString(2),cursor.getLong(0),cursor.getInt(1)!=0) else null
                }
                requirePublishedUpdateCopy(updated,entry,file.length(),app.packageName)
                return true
            }catch(error:Exception){app.contentResolver.delete(uri,null,null);saved.remove("publicUri");saveReceipt(saved);throw error}
        }
        if(app.checkSelfPermission(android.Manifest.permission.WRITE_EXTERNAL_STORAGE)!=PackageManager.PERMISSION_GRANTED)return false
        @Suppress("DEPRECATION") val publicFolder=File(Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS),"Reze").apply{mkdirs()}
        val previous=saved.optString("publicPath")
        if(previous.isNotBlank()) {
            val fileBefore=File(previous)
            if(fileBefore.canonicalFile.parentFile==publicFolder.canonicalFile && fileBefore.isFile && hash(fileBefore)==saved.getString("sha256"))return true
        }
        val target=File.createTempFile("Reze-${saved.getString("version")}-",".apk",publicFolder)
        saved.put("publicPath",target.canonicalPath);saveReceipt(saved)
        try {
            file.copyTo(target,overwrite=true)
            require(hash(target)==saved.getString("sha256")){"Downloads copy checksum mismatch"}
            android.media.MediaScannerConnection.scanFile(app,arrayOf(target.absolutePath),arrayOf("application/vnd.android.package-archive"),null)
            return true
        }catch(error:Exception){target.delete();saved.remove("publicPath");saveReceipt(saved);throw error}
    }
    private fun clearInstalled(saved:JSONObject,file:File,record:File=receipt) {
        if(Build.VERSION.SDK_INT>=29) {
            val uri=Uri.parse(saved.optString("publicUri"))
            if(uri.authority=="media" && Regex("/(external|external_primary)/downloads/[0-9]+").matches(uri.path.orEmpty()))runCatching {
                app.contentResolver.query(uri,arrayOf(MediaStore.MediaColumns.OWNER_PACKAGE_NAME),null,null,null)?.use{cursor->if(cursor.moveToFirst()&&cursor.getString(0)==app.packageName)app.contentResolver.delete(uri,null,null)}
            }
        }else {
            val path=saved.optString("publicPath")
            @Suppress("DEPRECATION") val parent=File(Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS),"Reze").canonicalFile
            if(path.isNotBlank())runCatching {val publicFile=File(path);if(publicFile.canonicalFile.parentFile==parent && hash(publicFile)==saved.getString("sha256"))publicFile.delete()}
        }
        file.delete();record.delete()
    }
    suspend fun restore() {
        if(restored || mutable.value.checking)return
        restored=true;mutable.value=mutable.value.copy(checking=true)
        try {
            withContext(Dispatchers.IO) {
                for(record in folder.listFiles().orEmpty().filter{Regex("download-\\d+\\.\\d+\\.\\d+\\.json").matches(it.name)}.take(64))runCatching {
                    require(record.length()<=8192);val previous=JSONObject(record.readText());val target=previous.getString("version");stableVersion(target)
                    val name=previous.getString("name");require(Regex("Reze-"+Regex.escape(target)+"-(arm64|x86_64|armeabi-v7a)-release\\.apk").matches(name))
                    if(!newerVersion(target,BuildConfig.VERSION_NAME)&&BuildConfig.VERSION_CODE.toLong()>=previous.getLong("versionCode"))clearInstalled(previous,File(folder,name),record)
                }
                if(!receipt.exists())return@withContext
                require(receipt.length()<=8192)
                val saved=JSONObject(receipt.readText());val name=saved.getString("name");val target=saved.getString("version")
                stableVersion(target);require(Regex("Reze-"+Regex.escape(target)+"-(arm64|x86_64|armeabi-v7a)-release\\.apk").matches(name))
                val file=File(folder,name);require(file.canonicalFile.parentFile==folder.canonicalFile)
                // Installation success is observed on a subsequent app launch, not
                // inferred from opening (or cancelling) Android's installer.
                if(!newerVersion(target,BuildConfig.VERSION_NAME) && BuildConfig.VERSION_CODE.toLong()>=saved.getLong("versionCode")) {clearInstalled(saved,file);return@withContext}
                val info=UpdateRelease(target,name,officialAsset(saved.getString("url")),officialAsset(saved.getString("sums")),saved.getLong("size"))
                require(info.size in 1..536_870_912 && file.length()==info.size && hash(file)==saved.getString("sha256")){"Saved installer changed"}
                release=info;readyRelease=info;verifyUpgrade(file)
                readyFile=file
                val publication=runCatching{publishDownload(file,saved)}
                val public=publication.getOrDefault(false)
                mutable.value=mutable.value.copy(version=target,ready=true,publicCopy=public,status=updateDownloadStatus(public,publication.exceptionOrNull()?.message))
            }
        }catch(error:Exception){mutable.value=mutable.value.copy(status="Saved update unavailable: ${error.message}")}
        finally {mutable.value=mutable.value.copy(checking=false)}
    }
    fun preference(automatic:Boolean?=null,checkOnOpen:Boolean?=null) {
        mutable.value=mutable.value.copy(automatic=automatic ?: mutable.value.automatic,checkOnOpen=checkOnOpen ?: mutable.value.checkOnOpen)
        prefs.edit().apply{automatic?.let{putBoolean("automatic",it)};checkOnOpen?.let{putBoolean("checkOnOpen",it)}}.apply()
    }
    private fun connection(raw:String):HttpURLConnection {
        var next=raw
        repeat(6){
            val url=URL(next)
            require(url.protocol=="https" && url.host in setOf("api.github.com","github.com","release-assets.githubusercontent.com","objects.githubusercontent.com")){"Untrusted update redirect"}
            val connection=openConnection(url).apply{connectTimeout=15000;readTimeout=30000;instanceFollowRedirects=false;setRequestProperty("User-Agent","Reze-updater")}
            if(connection.responseCode in 300..399){val location=connection.getHeaderField("Location") ?: error("Missing redirect");next=URL(url,location).toString();connection.disconnect()}
            else {require(connection.responseCode==200){"Update server returned ${connection.responseCode}"};return connection}
        }
        error("Too many update redirects")
    }
    private fun read(raw:String,limit:Int):String {
        val conn=connection(raw)
        try {return conn.inputStream.use{input->val output=java.io.ByteArrayOutputStream();val buffer=ByteArray(8192);while(true){val count=input.read(buffer);if(count<0)break;require(output.size()+count<=limit){"Update response too large"};output.write(buffer,0,count)};output.toString("UTF-8")}}
        finally{conn.disconnect()}
    }
    suspend fun check() {
        if(!restored)restore()
        if(mutable.value.checking)return
        mutable.value=mutable.value.copy(checking=true,status="Checking published releases…")
        try {
            val info=withContext(Dispatchers.IO){
                val json=JSONObject(read("https://api.github.com/repos/YashMahawa/reze/releases/latest",1_000_000))
                val version=json.getString("tag_name").removePrefix("v")
                if(json.optBoolean("draft") || json.optBoolean("prerelease") || !newerVersion(version,BuildConfig.VERSION_NAME))null
                else {
                    val abi=if("arm64-v8a" in Build.SUPPORTED_ABIS)"arm64" else if("x86_64" in Build.SUPPORTED_ABIS)"x86_64" else "armeabi-v7a"
                    val name="Reze-$version-$abi-release.apk";val assets=json.getJSONArray("assets")
                    val entries=(0 until assets.length()).map{assets.getJSONObject(it)}
                    val apk=entries.firstOrNull{it.getString("name")==name} ?: error("No update APK for this phone architecture")
                    val sums=entries.firstOrNull{it.getString("name")=="SHA256SUMS"} ?: error("Incomplete published release")
                    val size=apk.getLong("size");require(size in 1..536_870_912)
                    UpdateRelease(version,name,officialAsset(apk.getString("browser_download_url")),officialAsset(sums.getString("browser_download_url")),size)
                }
            }
            if(info!=null && info.version==readyRelease?.version && readyFile?.isFile==true) {
                mutable.value=mutable.value.copy(checking=false,status="Verified Reze ${info.version} is already downloaded.");return
            }
            if(info==null && readyFile?.isFile==true) {mutable.value=mutable.value.copy(checking=false);return}
            release=info
            mutable.value=mutable.value.copy(checking=false,version=info?.version,ready=false,publicCopy=false,status=if(info==null)"You're on the latest published version." else "Reze ${info.version} is available.")
            if(info!=null){notifyAvailable();if(mutable.value.automatic)download()}
        } catch(error:Exception){mutable.value=mutable.value.copy(checking=false,status="Couldn't check updates: ${error.message}. Notes still work offline.")}
    }
    suspend fun download() {
        val info=release ?: return
        if(mutable.value.checking)return
        if(readyFile?.isFile==true && readyRelease?.version==info.version) {
            saveToDownloads()
            return
        }
        mutable.value=mutable.value.copy(checking=true,status="Downloading and verifying APK…")
        try {
            val (file,publication)=withContext(Dispatchers.IO){
                val expected=releaseChecksum(read(info.sums,65_536),info.name)
                val temporary=File.createTempFile("apk-",".part",folder)
                try {
                    val digest=MessageDigest.getInstance("SHA-256");var count=0L;val conn=connection(info.url)
                    try {conn.inputStream.use{input->temporary.outputStream().use{output->val buffer=ByteArray(256*1024);while(true){val n=input.read(buffer);if(n<0)break;count+=n;require(count<=info.size);digest.update(buffer,0,n);output.write(buffer,0,n)}}}}finally{conn.disconnect()}
                    val actual=digest.digest().joinToString(""){"%02x".format(it)}
                    require(count==info.size && actual==expected){"APK checksum mismatch"}
                    val versionCode=verifyUpgrade(temporary,info)
                    val destination=File(folder,info.name);require(temporary.renameTo(destination)){"Could not stage APK"}
                    val saved=JSONObject().put("version",info.version).put("name",info.name).put("url",info.url).put("sums",info.sums).put("size",info.size).put("sha256",expected).put("versionCode",versionCode)
                    saveReceipt(saved)
                    // Downloads publishing is not required for safe installation.
                    // A provider/storage failure must not discard a verified APK.
                    destination to runCatching{publishDownload(destination,saved)}
                } finally{temporary.delete()}
            }
            readyFile=file;readyRelease=info
            val public=publication.getOrDefault(false)
            mutable.value=mutable.value.copy(checking=false,ready=true,publicCopy=public,status=updateDownloadStatus(public,publication.exceptionOrNull()?.message)+" Android will ask you to approve installation; the download is removed only after a successful upgrade.")
            notifyAvailable()
        }catch(error:Exception){
            val retained=readyFile?.isFile==true && readyRelease!=null
            mutable.value=mutable.value.copy(checking=false,version=if(retained)readyRelease?.version else mutable.value.version,ready=retained,status=if(retained)"Update download failed: ${error.message}. Verified Reze ${readyRelease?.version} remains ready to install." else "Update download failed: ${error.message}")
        }
    }
    suspend fun saveToDownloads() {
        val file=readyFile?.takeIf{it.isFile} ?: return
        if(mutable.value.checking)return
        mutable.value=mutable.value.copy(checking=true,status="Saving verified APK to Downloads…")
        try {
            val public=withContext(Dispatchers.IO){
                require(receipt.isFile){"Saved update details are missing; check for updates again"}
                publishDownload(file,JSONObject(receipt.readText()))
            }
            mutable.value=mutable.value.copy(checking=false,publicCopy=public,status=updateDownloadStatus(public))
        }catch(error:Exception){
            mutable.value=mutable.value.copy(checking=false,publicCopy=false,status=updateDownloadStatus(false,error.message))
        }
    }
    fun storagePermissionDenied() {
        mutable.value=mutable.value.copy(publicCopy=false,status="Android storage permission was denied. The verified APK is still ready to install privately; you can grant storage access and retry saving a Downloads copy.")
    }
    internal fun verifyUpgrade(file:File,expected:UpdateRelease?=release):Long {
        val pm=app.packageManager
        val (incoming,installed)=if(Build.VERSION.SDK_INT>=Build.VERSION_CODES.TIRAMISU) {
            val flags=PackageManager.PackageInfoFlags.of(PackageManager.GET_SIGNING_CERTIFICATES.toLong())
            (pm.getPackageArchiveInfo(file.absolutePath,flags) ?: error("Invalid APK package")) to pm.getPackageInfo(app.packageName,flags)
        }else {
            val flags=if(Build.VERSION.SDK_INT>=Build.VERSION_CODES.P)PackageManager.GET_SIGNING_CERTIFICATES else {
                @Suppress("DEPRECATION")
                PackageManager.GET_SIGNATURES
            }
            @Suppress("DEPRECATION") val archive=pm.getPackageArchiveInfo(file.absolutePath,flags) ?: error("Invalid APK package")
            @Suppress("DEPRECATION") val current=pm.getPackageInfo(app.packageName,flags)
            archive to current
        }
        require(incoming.packageName==app.packageName && incoming.versionName==expected?.version){"APK identity mismatch"}
        require((incoming.applicationInfo?.flags ?: error("Missing APK application info")) and android.content.pm.ApplicationInfo.FLAG_DEBUGGABLE == 0){"Refusing a debug APK"}
        val code=PackageInfoCompat.getLongVersionCode(incoming)
        val oldCode=PackageInfoCompat.getLongVersionCode(installed)
        require(code>oldCode){"APK is not an upgrade"}
        fun signatures(info:android.content.pm.PackageInfo):List<android.content.pm.Signature>? {
            if(Build.VERSION.SDK_INT>=Build.VERSION_CODES.P)return info.signingInfo?.apkContentsSigners?.toList()
            @Suppress("DEPRECATION")
            return info.signatures?.toList()
        }
        val incomingSignatures=signatures(incoming)
        require(!incomingSignatures.isNullOrEmpty() && incomingSignatures.toSet()==signatures(installed)?.toSet()){ "APK upgrade certificate mismatch" }
        return code
    }
    fun install(activity:android.app.Activity) {
        val file=readyFile ?: return
        if(!app.packageManager.canRequestPackageInstalls()) {
            activity.startActivity(Intent(android.provider.Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES,Uri.parse("package:${app.packageName}")))
            mutable.value=mutable.value.copy(status="Allow installs from Reze, then tap Install update again.");return
        }
        verifyUpgrade(file,readyRelease)
        val uri=FileProvider.getUriForFile(app,"${app.packageName}.share",file)
        activity.startActivity(Intent(Intent.ACTION_VIEW).setDataAndType(uri,"application/vnd.android.package-archive").addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION))
    }
    fun notifyAvailable() {
        if(mutable.value.version==null)return
        if(Build.VERSION.SDK_INT>=33 && app.checkSelfPermission(android.Manifest.permission.POST_NOTIFICATIONS)!=PackageManager.PERMISSION_GRANTED)return
        val manager=app.getSystemService(NotificationManager::class.java)
        manager.createNotificationChannel(NotificationChannel("updates","App updates",NotificationManager.IMPORTANCE_DEFAULT))
        val intent=PendingIntent.getActivity(app,91,Intent(app,MainActivity::class.java).putExtra("showUpdates",true),PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE)
        manager.notify(91,NotificationCompat.Builder(app,"updates").setSmallIcon(R.drawable.symbol_file).setContentTitle("Reze update").setContentText(mutable.value.status).setContentIntent(intent).setAutoCancel(true).build())
    }
}
