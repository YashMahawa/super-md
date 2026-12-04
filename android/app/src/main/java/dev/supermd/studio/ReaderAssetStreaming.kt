package dev.supermd.studio

import android.content.ContentResolver
import android.net.Uri
import android.provider.DocumentsContract
import java.io.File
import java.io.InputStream
import java.security.MessageDigest
import java.util.LinkedHashMap
import java.util.concurrent.CountDownLatch

internal sealed interface ReaderAssetTarget {
    val noteUri: String?
    val noteRelative: String?
    val assetDirectory: String?

    data class LocalFile(
        val root: File,
        val file: File,
        override val noteUri: String? = null,
        override val noteRelative: String? = null,
        override val assetDirectory: String? = null,
    ) : ReaderAssetTarget

    data class SafDocument(
        val uri: Uri,
        val identity: String,
        override val noteUri: String?,
        override val noteRelative: String?,
        override val assetDirectory: String? = null,
    ) : ReaderAssetTarget
}

internal data class ReaderAssetSource(
    val mime: String,
    val fingerprint: String,
    val size: Long,
    val open: () -> InputStream,
    val target: ReaderAssetTarget? = null,
)

internal fun readerAssetFingerprint(identity: String, size: Long, modified: Long): String {
    val bytes = "$identity\u0000$size\u0000$modified".toByteArray(Charsets.UTF_8)
    return MessageDigest.getInstance("SHA-256").digest(bytes).joinToString("") { "%02x".format(it) }
}

internal fun readerAssetFingerprint(identity: String, size: Long, modified: Long, open: () -> InputStream): String {
    if (size >= 0L) {
        require(size <= MAX_READER_ASSET_BYTES) { "Image exceeds 25 MB" }
    }
    if (modified > 0L && size >= 0L) {
        return readerAssetFingerprint(identity, size, modified)
    }
    val digest = MessageDigest.getInstance("SHA-256")
    digest.update(identity.toByteArray(Charsets.UTF_8))
    var consumed = 0L
    open().use { stream ->
        val buffer = ByteArray(8192)
        while (true) {
            val count = stream.read(buffer)
            if (count < 0) break
            consumed += count
            require(consumed <= MAX_READER_ASSET_BYTES) { "Image exceeds 25 MB" }
            digest.update(buffer, 0, count)
        }
    }
    return digest.digest().joinToString("") { "%02x".format(it) }
}

private val URI_SCHEME_PREFIX = Regex("^[a-zA-Z][a-zA-Z0-9+.-]*:")
private val ENCODED_SEPARATOR_PATTERN = Regex("(?i)%2f|%5c")

internal fun validateRelativeAssetSource(source: String): String {
    require(
        source.isNotBlank() &&
            source.length <= 4096 &&
            !source.startsWith('/') &&
            !source.startsWith('\\') &&
            !source.startsWith("//") &&
            !source.contains('\u0000') &&
            !URI_SCHEME_PREFIX.containsMatchIn(source),
    ) { "Invalid image path" }
    require(!ENCODED_SEPARATOR_PATTERN.containsMatchIn(source)) { "Encoded path separators are not allowed" }
    val decoded = Uri.decode(source)
    require(
        decoded.isNotBlank() &&
            !decoded.startsWith('/') &&
            !decoded.startsWith('\\') &&
            !decoded.contains('\u0000') &&
            !URI_SCHEME_PREFIX.containsMatchIn(decoded),
    ) { "Invalid image path" }
    return decoded
}

/** Resolve a note-relative path without allowing encoded separators or tree-root escape. */
internal fun readerAssetPathParts(parent: String, source: String): List<String> {
    val decoded = validateRelativeAssetSource(source)
    val stack = ArrayDeque<String>()
    (if (parent.isEmpty()) "" else "$parent/").plus(decoded).replace('\\', '/').split('/').forEach { part ->
        when (part) {
            "", "." -> Unit
            ".." -> if (stack.isEmpty()) error("Image escapes the selected folder") else stack.removeLast()
            else -> stack.addLast(part)
        }
    }
    require(stack.isNotEmpty()) { "Invalid image path" }
    return stack.toList()
}

internal data class IndexedFolderEntry(
    val documentId: String,
    val uri: Uri,
    val displayName: String,
    val mimeType: String?,
) {
    val isDirectory: Boolean get() = mimeType == DocumentsContract.Document.MIME_TYPE_DIR
    val isFile: Boolean get() = !isDirectory
}

internal data class SafAssetMetadata(
    val displayName: String?,
    val mimeType: String?,
    val size: Long,
    val lastModified: Long,
)

internal fun querySafAssetMetadata(
    resolver: ContentResolver,
    uri: Uri,
    missingError: () -> Throwable = { LinkedAssetAccessRequiredException() },
): SafAssetMetadata {
    val cursor = resolver.query(uri, SAF_ASSET_METADATA_PROJECTION, null, null, null) ?: throw missingError()
    cursor.use {
        if (!it.moveToFirst()) throw missingError()
        val nameIndex = it.getColumnIndex(DocumentsContract.Document.COLUMN_DISPLAY_NAME)
        val mimeIndex = it.getColumnIndex(DocumentsContract.Document.COLUMN_MIME_TYPE)
        val sizeIndex = it.getColumnIndex(DocumentsContract.Document.COLUMN_SIZE)
        val modifiedIndex = it.getColumnIndex(DocumentsContract.Document.COLUMN_LAST_MODIFIED)
        val displayName = if (nameIndex >= 0 && !it.isNull(nameIndex)) it.getString(nameIndex)?.takeIf(String::isNotBlank) else null
        val cursorMime = if (mimeIndex >= 0 && !it.isNull(mimeIndex)) it.getString(mimeIndex)?.takeIf(String::isNotBlank) else null
        val mimeType = cursorMime ?: resolver.getType(uri)
        require(mimeType != DocumentsContract.Document.MIME_TYPE_DIR) { "Linked file is not a regular file" }
        val size = if (sizeIndex >= 0 && !it.isNull(sizeIndex)) it.getLong(sizeIndex) else -1L
        val lastModified = if (modifiedIndex >= 0 && !it.isNull(modifiedIndex)) it.getLong(modifiedIndex) else 0L
        return SafAssetMetadata(displayName, mimeType, size, lastModified)
    }
}

private val SAF_ASSET_METADATA_PROJECTION = arrayOf(
    DocumentsContract.Document.COLUMN_DISPLAY_NAME,
    DocumentsContract.Document.COLUMN_MIME_TYPE,
    DocumentsContract.Document.COLUMN_SIZE,
    DocumentsContract.Document.COLUMN_LAST_MODIFIED,
)

private val SAF_DIRECTORY_PROJECTION = arrayOf(
    DocumentsContract.Document.COLUMN_DOCUMENT_ID,
    DocumentsContract.Document.COLUMN_DISPLAY_NAME,
    DocumentsContract.Document.COLUMN_MIME_TYPE,
)

/** Per-tab SAF directory entry index coalescing concurrent lookups per folder level. */
internal class ReaderFolderIndex(private val maxCachedFolders: Int = 256) {
    private data class Key(val noteId: String, val treeUri: String, val parentDocumentId: String)

    private class InFlight {
        val latch = CountDownLatch(1)
        @Volatile var entries: Map<String, IndexedFolderEntry>? = null
        @Volatile var failure: Throwable? = null
    }

    private val lock = Any()
    private val cached = LinkedHashMap<Key, Map<String, IndexedFolderEntry>>(16, .75f, true)
    private val inFlight = mutableMapOf<Key, InFlight>()
    private var globalGeneration = 0L
    private val noteGenerations = mutableMapOf<String, Long>()

    fun resolve(
        resolver: ContentResolver,
        noteId: String,
        treeUri: Uri,
        rootDocumentId: String,
        parts: List<String>,
    ): IndexedFolderEntry {
        require(parts.isNotEmpty()) { "Invalid image path" }
        var currentDocumentId = rootDocumentId
        for ((index, part) in parts.withIndex()) {
            val children = listChildren(resolver, noteId, treeUri, currentDocumentId)
            val entry = children[part] ?: throw LinkedAssetAccessRequiredException()
            if (index < parts.lastIndex) {
                if (!entry.isDirectory) throw LinkedAssetAccessRequiredException()
                currentDocumentId = entry.documentId
            } else {
                require(entry.isFile) { "Linked file is not a regular file" }
                return entry
            }
        }
        throw LinkedAssetAccessRequiredException()
    }

    private fun listChildren(
        resolver: ContentResolver,
        noteId: String,
        treeUri: Uri,
        parentDocumentId: String,
    ): Map<String, IndexedFolderEntry> {
        val key = Key(noteId, treeUri.toString(), parentDocumentId)
        val pending: InFlight
        val owner: Boolean
        val startGlobalGeneration: Long
        val startNoteGeneration: Long
        synchronized(lock) {
            cached[key]?.let { return it }
            val existing = inFlight[key]
            if (existing != null) {
                pending = existing
                owner = false
                startGlobalGeneration = 0L
                startNoteGeneration = 0L
            } else {
                pending = InFlight()
                inFlight[key] = pending
                owner = true
                startGlobalGeneration = globalGeneration
                startNoteGeneration = noteGenerations[noteId] ?: 0L
            }
        }
        if (!owner) {
            pending.latch.await()
            pending.failure?.let { throw it }
            return pending.entries ?: throw LinkedAssetAccessRequiredException()
        }
        try {
            val loaded = queryChildren(resolver, treeUri, parentDocumentId)
            synchronized(lock) {
                inFlight.remove(key)
                if (globalGeneration == startGlobalGeneration && (noteGenerations[noteId] ?: 0L) == startNoteGeneration) {
                    cached[key] = loaded
                    while (cached.size > maxCachedFolders) {
                        val oldest = cached.keys.firstOrNull() ?: break
                        cached.remove(oldest)
                    }
                }
                pending.entries = loaded
            }
            pending.latch.countDown()
            return loaded
        } catch (error: Throwable) {
            synchronized(lock) {
                inFlight.remove(key)
                pending.failure = error
            }
            pending.latch.countDown()
            throw error
        }
    }

    private fun queryChildren(
        resolver: ContentResolver,
        treeUri: Uri,
        parentDocumentId: String,
    ): Map<String, IndexedFolderEntry> {
        val childrenUri = DocumentsContract.buildChildDocumentsUriUsingTree(treeUri, parentDocumentId)
        val cursor = resolver.query(childrenUri, SAF_DIRECTORY_PROJECTION, null, null, null)
            ?: throw LinkedAssetAccessRequiredException()
        cursor.use {
            val idIndex = it.getColumnIndex(DocumentsContract.Document.COLUMN_DOCUMENT_ID)
            val nameIndex = it.getColumnIndex(DocumentsContract.Document.COLUMN_DISPLAY_NAME)
            val mimeIndex = it.getColumnIndex(DocumentsContract.Document.COLUMN_MIME_TYPE)
            val entries = LinkedHashMap<String, IndexedFolderEntry>()
            while (it.moveToNext()) {
                val docId = if (idIndex >= 0 && !it.isNull(idIndex)) it.getString(idIndex) else null
                if (docId.isNullOrEmpty()) continue
                val childUri = DocumentsContract.buildDocumentUriUsingTree(treeUri, docId)
                val name = if (nameIndex >= 0 && !it.isNull(nameIndex)) it.getString(nameIndex)
                    else querySingleColumn(resolver, childUri, DocumentsContract.Document.COLUMN_DISPLAY_NAME)
                if (name.isNullOrEmpty()) continue
                val mime = if (mimeIndex >= 0 && !it.isNull(mimeIndex)) it.getString(mimeIndex)
                    else querySingleColumn(resolver, childUri, DocumentsContract.Document.COLUMN_MIME_TYPE)
                entries.putIfAbsent(name, IndexedFolderEntry(docId, childUri, name, mime))
            }
            return entries
        }
    }

    private fun querySingleColumn(resolver: ContentResolver, uri: Uri, column: String): String? =
        runCatching {
            resolver.query(uri, arrayOf(column), null, null, null)?.use { cursor ->
                val index = cursor.getColumnIndex(column)
                if (index >= 0 && cursor.moveToFirst() && !cursor.isNull(index)) cursor.getString(index) else null
            }
        }.getOrNull()

    fun clearNote(noteId: String) {
        synchronized(lock) {
            noteGenerations[noteId] = (noteGenerations[noteId] ?: 0L) + 1L
            val iterator = cached.keys.iterator()
            while (iterator.hasNext()) {
                if (iterator.next().noteId == noteId) iterator.remove()
            }
        }
    }

    fun clear() {
        synchronized(lock) {
            globalGeneration++
            noteGenerations.clear()
            cached.clear()
        }
    }

    internal fun hasNoteEntries(noteId: String): Boolean = synchronized(lock) {
        cached.keys.any { it.noteId == noteId }
    }
}

/** Enforces the byte ceiling even when a content provider cannot report a size. */

/** No note picture the app reads may exceed this. */
internal const val MAX_READER_ASSET_BYTES = 25_000_000L
