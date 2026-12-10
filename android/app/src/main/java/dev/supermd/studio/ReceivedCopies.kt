package dev.supermd.studio

import android.content.Context
import android.net.Uri
import java.io.File
import java.security.MessageDigest

/**
 * Notes opened from apps that only lend a temporary grant (WhatsApp, Gmail,
 * most file managers) are copied into Reze's own storage, as PDF readers do,
 * and edited there. The copy survives restarts and never needs its access
 * restored. Opening the same file again reuses its copy, edits included.
 */
internal object ReceivedCopies {
    private const val PREFS = "received-copies"
    private const val KEEP_UNEDITED_MS = 30L * 24 * 60 * 60 * 1000

    fun folder(context: Context): File = File(context.filesDir, "received").apply { mkdirs() }

    fun isReceived(context: Context, uri: String?): Boolean {
        val path = uri?.let(Uri::parse)?.takeIf { it.scheme == "file" }?.path ?: return false
        return File(path).parentFile?.canonicalPath == folder(context).canonicalPath
    }

    /** True when the system kept a lasting read grant for [uri]. */
    fun keepsAccess(context: Context, uri: Uri): Boolean =
        uri.scheme != "content" ||
            uri.authority == "${context.packageName}.share" ||
            context.contentResolver.persistedUriPermissions.any { it.uri == uri && it.isReadPermission }

    /**
     * Store [bytes] (named [displayName] by the sending app) and return the copy.
     * Portable notes take the .reze extension; plain Markdown keeps its own.
     */
    fun store(context: Context, displayName: String?, bytes: ByteArray, portable: Boolean): File {
        val hash = sha256(bytes)
        val prefs = context.getSharedPreferences(PREFS, 0)
        prefs.getString("file:$hash", null)?.let(::File)?.takeIf(File::isFile)?.let { return it }
        val raw = displayName?.substringAfterLast('/')?.takeIf(String::isNotBlank) ?: "Note.md"
        val safe = raw.replace(Regex("[\\\\/:*?\"<>|\\u0000-\\u001f]"), "_").take(120)
        val dot = safe.lastIndexOf('.')
        val stem = (if (dot > 0) safe.substring(0, dot) else safe).ifBlank { "Note" }
        val extension = when {
            portable -> "reze"
            dot > 0 -> safe.substring(dot + 1).lowercase()
            else -> "md"
        }
        val dir = folder(context)
        var file = File(dir, "$stem.$extension")
        var n = 2
        while (file.exists()) file = File(dir, "$stem ($n).$extension").also { n++ }
        val staged = File(dir, ".${file.name}.part")
        staged.writeBytes(bytes)
        check(staged.renameTo(file)) { "Could not keep a copy of the note" }
        prefs.edit().putString("file:$hash", file.path).putString("hash:${file.name}", hash).apply()
        return file
    }

    /** Remove copies never edited and untouched for 30 days, unless open. */
    fun prune(context: Context, open: Set<String>) {
        val prefs = context.getSharedPreferences(PREFS, 0)
        val now = System.currentTimeMillis()
        val edit = prefs.edit()
        folder(context).listFiles()?.forEach { file ->
            if (file.name.startsWith('.')) { if (now - file.lastModified() > 86_400_000) file.delete(); return@forEach }
            if (Uri.fromFile(file).toString() in open) return@forEach
            val hash = prefs.getString("hash:${file.name}", null) ?: return@forEach
            if (now - file.lastModified() < KEEP_UNEDITED_MS) return@forEach
            if (runCatching { sha256(file.readBytes()) }.getOrNull() != hash) return@forEach
            if (file.delete()) edit.remove("hash:${file.name}").remove("file:$hash")
        }
        edit.apply()
    }

    fun sha256(bytes: ByteArray): String =
        MessageDigest.getInstance("SHA-256").digest(bytes).joinToString("") { "%02x".format(it) }
}
