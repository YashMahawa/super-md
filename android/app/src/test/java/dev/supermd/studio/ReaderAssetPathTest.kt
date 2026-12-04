package dev.supermd.studio

import android.app.Application
import android.content.ContentProvider
import android.content.ContentValues
import android.content.Context
import android.content.Intent
import android.content.pm.ProviderInfo
import android.database.Cursor
import android.database.MatrixCursor
import android.net.Uri
import android.os.Bundle
import android.os.Looper
import android.os.ParcelFileDescriptor
import android.provider.DocumentsContract
import android.provider.OpenableColumns
import androidx.lifecycle.ViewModelStore
import java.io.ByteArrayInputStream
import java.io.File
import java.io.FilterInputStream
import java.io.IOException
import java.nio.file.Files
import java.util.UUID
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.CountDownLatch
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicInteger
import java.util.concurrent.atomic.AtomicLong
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.shadows.ShadowContentResolver

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class ReaderAssetPathTest {
    private lateinit var app: Application
    private lateinit var tempDir: File
    private var previousAutosave: Boolean? = null
    private var previousRecent: String? = null
    private val workspaceKeys = mutableListOf<String>()
    private val viewModels = mutableListOf<ViewModelStore>()

    @Before fun setUp() {
        app = RuntimeEnvironment.getApplication()
        tempDir = Files.createTempDirectory("reader-asset-test").toFile()
        val prefs = app.getSharedPreferences("studio", Context.MODE_PRIVATE)
        previousAutosave = prefs.getBoolean("autosave", true)
        previousRecent = prefs.getString("recent", null)
        prefs.edit().putBoolean("autosave", false).commit()
    }

    @After fun tearDown() {
        viewModels.forEach { it.clear() }
        app.getSharedPreferences("studio", Context.MODE_PRIVATE).edit().apply {
            putBoolean("autosave", previousAutosave ?: true)
            if (previousRecent == null) remove("recent") else putString("recent", previousRecent)
        }.commit()
        ShadowContentResolver.reset()
        tempDir.deleteRecursively()
        workspaceKeys.forEach { File(app.filesDir, "workspaces/$it").deleteRecursively() }
    }












    @Test fun unsafePathsAndSymlinksFailBeforeOpeningAnyFile() {
        val env = createSharedFolderEnvironment(totalImagesInFolder = 1, imageBytes = 128)
        val model = newModel()
        val noteId = openNote(model, env.noteUri, relative = "Note.md")

        val rejectedSources = listOf(
            "../outside.png",
            "images/../../outside.png",
            "/etc/passwd",
            "\\windows\\win.ini",
            "//cdn.example/photo.png",
            "file:///etc/passwd",
            "https://evil.example/photo.png",
            "content://${env.authority}/document/vault%2Fimages%2Fimg-00.png",
            "images/photo\u0000.png",
            "images/photo%00.png",
            "images%2fphoto.png",
            "images%5cphoto.png",
        )
        for (unsafe in rejectedSources) {
            val failure = runCatching { model.resolveReaderAsset(noteId, unsafe) }.exceptionOrNull()
            assertNotNull("expected $unsafe to be rejected", failure)
        }
        assertEquals("no provider file opens on unsafe paths", 0, env.provider.imageOpenCount.get())
        assertEquals("no folder queries on rejected path syntax or root escape", 0, env.provider.childQueryCount("vault"))

        // Symlink inside app attachments pointing outside app storage is rejected before opening.
        val id = UUID.randomUUID().toString()
        val outside = File(tempDir, "outside-$id.png").apply { writeBytes(byteArrayOf(1, 2, 3, 4)) }
        val link = File(File(app.filesDir, "attachments").apply { mkdirs() }, "import-$id.png")
        try {
            val created = runCatching { Files.createSymbolicLink(link.toPath(), outside.toPath()); true }.getOrDefault(false)
            if (created) {
                assertThrows(IllegalArgumentException::class.java) {
                    model.resolveReaderAsset(noteId, "assets/import-$id.png")
                }
            }
        } finally {
            link.delete()
            outside.delete()
        }
    }

    private data class SharedFolderEnvironment(
        val authority: String,
        val treeUri: Uri,
        val noteUri: Uri,
        val otherUri: Uri,
        val provider: SharedFolderDocumentProvider,
    )

    private fun createSharedFolderEnvironment(
        totalImagesInFolder: Int,
        imageBytes: Int,
        initialModified: Long = 1_700_000_000_000L,
    ): SharedFolderEnvironment {
        val authority = "dev.supermd.test.streaming.${System.nanoTime()}"
        val treeUri = DocumentsContract.buildTreeDocumentUri(authority, "vault")
        val noteUri = DocumentsContract.buildDocumentUriUsingTree(treeUri, "vault/Note.md")
        val otherUri = DocumentsContract.buildDocumentUriUsingTree(treeUri, "vault/Other.md")
        val provider = SharedFolderDocumentProvider(tempDir, totalImagesInFolder, imageBytes, initialModified).also {
            it.attach(app, authority)
        }
        ShadowContentResolver.registerProviderInternal(authority, provider)
        val grantFlags = Intent.FLAG_GRANT_READ_URI_PERMISSION or
            Intent.FLAG_GRANT_WRITE_URI_PERMISSION or
            Intent.FLAG_GRANT_PERSISTABLE_URI_PERMISSION
        app.grantUriPermission(app.packageName, treeUri, grantFlags)
        app.grantUriPermission(app.packageName, noteUri, grantFlags)
        app.grantUriPermission(app.packageName, otherUri, grantFlags)
        app.contentResolver.takePersistableUriPermission(
            treeUri,
            Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION,
        )
        return SharedFolderEnvironment(authority, treeUri, noteUri, otherUri, provider)
    }

    private fun newModel(): StudioViewModel {
        val store = ViewModelStore().also(viewModels::add)
        val key = "reader-assets-${System.nanoTime()}".also(workspaceKeys::add)
        val model = StudioViewModel(app, key)
        store.put("model", model)
        return model
    }

    private fun openNote(model: StudioViewModel, uri: Uri, relative: String? = null): String {
        model.open(uri, relative = relative)
        await { model.state.value.tabs.any { it.uri == uri.toString() } }
        return model.state.value.tabs.single { it.uri == uri.toString() }.id
    }

    private fun await(timeoutMs: Long = 5_000, condition: () -> Boolean) {
        val deadline = System.currentTimeMillis() + timeoutMs
        val mainLooper = shadowOf(Looper.getMainLooper())
        while (System.currentTimeMillis() < deadline) {
            mainLooper.idle()
            if (condition()) return
            Thread.sleep(10)
        }
        mainLooper.idle()
        assertTrue("Condition was not met within ${timeoutMs}ms", condition())
    }
}

private class SharedFolderDocumentProvider(
    private val tempDir: File,
    totalImagesInFolder: Int,
    imageBytes: Int,
    initialModified: Long,
) : ContentProvider() {
    data class Entry(
        var documentId: String,
        var parentId: String?,
        var displayName: String,
        val mimeType: String,
        var file: File?,
        var reportedSize: Long,
        var lastModified: Long,
    )

    private val entries = ConcurrentHashMap<String, Entry>()
    private val childQueries = ConcurrentHashMap<String, AtomicInteger>()
    val imageOpenCount = AtomicInteger(0)

    init {
        val noteFile = File(tempDir, "Note.md").apply { writeText("# Shared folder note\n") }
        val otherFile = File(tempDir, "Other.md").apply { writeText("# Second shared folder note\n") }
        val sharedImageBacking = File(tempDir, "shared-raster.png").apply {
            outputStream().use { out ->
                val header = byteArrayOf(0x89.toByte(), 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a)
                if (imageBytes <= header.size) {
                    out.write(header.copyOf(imageBytes))
                } else {
                    out.write(header)
                    var remaining = imageBytes - header.size
                    val chunk = ByteArray(minOf(65_536, remaining)) { (it and 0xff).toByte() }
                    while (remaining > 0) {
                        val step = minOf(chunk.size, remaining)
                        out.write(chunk, 0, step)
                        remaining -= step
                    }
                }
            }
        }
        entries["vault"] = Entry("vault", null, "vault", DocumentsContract.Document.MIME_TYPE_DIR, null, 0L, 1_700_000_000_000L)
        entries["vault/Note.md"] = Entry("vault/Note.md", "vault", "Note.md", "text/markdown", noteFile, noteFile.length(), 1_700_000_000_000L)
        entries["vault/Other.md"] = Entry("vault/Other.md", "vault", "Other.md", "text/markdown", otherFile, otherFile.length(), 1_700_000_000_000L)
        entries["vault/images"] = Entry("vault/images", "vault", "images", DocumentsContract.Document.MIME_TYPE_DIR, null, 0L, 1_700_000_000_000L)
        for (index in 0 until totalImagesInFolder) {
            val name = if (index < 20) "img-%02d.png".format(index) else "extra-%02d.png".format(index)
            val docId = "vault/images/$name"
            val modified = if (initialModified > 0L) initialModified + index else initialModified
            entries[docId] = Entry(docId, "vault/images", name, "image/png", sharedImageBacking, imageBytes.toLong(), modified)
        }
    }

    fun attach(context: Context, authority: String) {
        val info = ProviderInfo().apply {
            this.authority = authority
            exported = true
            grantUriPermissions = true
        }
        attachInfo(context, info)
    }

    fun childQueryCount(parentDocumentId: String): Int = childQueries[parentDocumentId]?.get() ?: 0

    fun updateLastModified(documentId: String, lastModified: Long) {
        entries.computeIfPresent(documentId) { _, entry -> entry.copy(lastModified = lastModified) }
    }

    fun overwriteImageBytes(documentId: String, bytes: ByteArray, lastModified: Long) {
        val replacement = File(tempDir, "custom-${UUID.randomUUID()}.png").apply { writeBytes(bytes) }
        entries.computeIfPresent(documentId) { _, entry ->
            entry.copy(file = replacement, reportedSize = bytes.size.toLong(), lastModified = lastModified)
        }
    }

    fun putCustomEntry(documentId: String, name: String, mime: String, file: File, reportedSize: Long, lastModified: Long) {
        val parent = documentId.substringBeforeLast('/')
        entries[documentId] = Entry(documentId, parent, name, mime, file, reportedSize, lastModified)
    }

    override fun onCreate(): Boolean = true

    override fun query(
        uri: Uri,
        projection: Array<out String>?,
        selection: String?,
        selectionArgs: Array<out String>?,
        sortOrder: String?,
    ): Cursor {
        val path = uri.pathSegments
        if (path.lastOrNull() == "children") {
            val parentId = DocumentsContract.getDocumentId(uri)
            childQueries.computeIfAbsent(parentId) { AtomicInteger(0) }.incrementAndGet()
            val columns = projection ?: arrayOf(
                DocumentsContract.Document.COLUMN_DOCUMENT_ID,
                DocumentsContract.Document.COLUMN_DISPLAY_NAME,
                DocumentsContract.Document.COLUMN_MIME_TYPE,
            )
            return MatrixCursor(columns).apply {
                entries.values
                    .filter { it.parentId == parentId }
                    .sortedBy { it.displayName }
                    .forEach { child -> addRow(rowFor(child, columns)) }
            }
        }
        val docId = DocumentsContract.getDocumentId(uri)
        val entry = entries[docId] ?: return MatrixCursor(projection ?: arrayOf(OpenableColumns.DISPLAY_NAME))
        val columns = projection ?: arrayOf(
            DocumentsContract.Document.COLUMN_DOCUMENT_ID,
            DocumentsContract.Document.COLUMN_DISPLAY_NAME,
            DocumentsContract.Document.COLUMN_MIME_TYPE,
            DocumentsContract.Document.COLUMN_SIZE,
            DocumentsContract.Document.COLUMN_LAST_MODIFIED,
        )
        return MatrixCursor(columns).apply { addRow(rowFor(entry, columns)) }
    }

    private fun rowFor(entry: Entry, columns: Array<out String>): Array<Any?> =
        columns.map { col ->
            when (col) {
                DocumentsContract.Document.COLUMN_DOCUMENT_ID -> entry.documentId
                DocumentsContract.Document.COLUMN_DISPLAY_NAME, OpenableColumns.DISPLAY_NAME -> entry.displayName
                DocumentsContract.Document.COLUMN_MIME_TYPE -> entry.mimeType
                DocumentsContract.Document.COLUMN_SIZE, OpenableColumns.SIZE ->
                    if (entry.reportedSize >= 0L) entry.reportedSize else null
                DocumentsContract.Document.COLUMN_LAST_MODIFIED ->
                    if (entry.lastModified > 0L) entry.lastModified else null
                else -> null
            }
        }.toTypedArray()

    override fun getType(uri: Uri): String? = entries[DocumentsContract.getDocumentId(uri)]?.mimeType

    override fun call(method: String, arg: String?, extras: Bundle?): Bundle? {
        if (method == "android:renameDocument" && extras != null) {
            @Suppress("DEPRECATION")
            val sourceUri = extras.getParcelable<Uri>("uri") ?: return null
            val newName = extras.getString(DocumentsContract.Document.COLUMN_DISPLAY_NAME)
                ?: extras.getString(Intent.EXTRA_TITLE)
                ?: return null
            val oldId = DocumentsContract.getDocumentId(sourceUri)
            val existing = entries.remove(oldId) ?: return null
            val parent = existing.parentId
            val newId = if (parent.isNullOrEmpty()) newName else "$parent/$newName"
            val updated = existing.copy(documentId = newId, displayName = newName)
            entries[newId] = updated
            val renamedUri = if (DocumentsContract.isTreeUri(sourceUri)) {
                DocumentsContract.buildDocumentUriUsingTree(sourceUri, newId)
            } else {
                DocumentsContract.buildDocumentUri(sourceUri.authority, newId)
            }
            return Bundle().apply { putParcelable("uri", renamedUri) }
        }
        return super.call(method, arg, extras)
    }

    override fun insert(uri: Uri, values: ContentValues?): Uri? = null
    override fun delete(uri: Uri, selection: String?, selectionArgs: Array<out String>?): Int = 0
    override fun update(uri: Uri, values: ContentValues?, selection: String?, selectionArgs: Array<out String>?): Int = 0

    override fun openFile(uri: Uri, mode: String): ParcelFileDescriptor {
        val docId = DocumentsContract.getDocumentId(uri)
        val entry = entries[docId] ?: throw java.io.FileNotFoundException("Missing $docId")
        val file = entry.file ?: throw java.io.FileNotFoundException("Directory $docId cannot be opened")
        if (entry.mimeType.startsWith("image/")) {
            imageOpenCount.incrementAndGet()
        }
        val flags = when (mode) {
            "r" -> ParcelFileDescriptor.MODE_READ_ONLY
            "rw" -> ParcelFileDescriptor.MODE_READ_WRITE
            "wt", "w" -> ParcelFileDescriptor.MODE_WRITE_ONLY or ParcelFileDescriptor.MODE_CREATE or ParcelFileDescriptor.MODE_TRUNCATE
            else -> throw java.io.FileNotFoundException("Unsupported mode $mode")
        }
        return ParcelFileDescriptor.open(file, flags)
    }
}
