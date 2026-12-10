package dev.supermd.studio

import android.content.ContentResolver
import android.content.Context
import android.net.Uri
import android.os.ParcelFileDescriptor
import java.io.File
import java.io.InputStream
import java.io.OutputStream

/**
 * Every document, picture, font, theme or link target the app opens goes
 * through here, not only "Open with" intents: the descriptor's real path is
 * checked against the app's private storage (and /proc, /data/data…) before
 * a byte is read or written, so a crafted URI, a redirecting provider or a
 * symlink cannot make the app read its own files into a note or overwrite
 * them. A write is checked read-only before its (possibly truncating) mode opens it,
 * and again once open.
 */
internal object GuardedIo {
    @Volatile private var app: Context? = null

    /** The application context the checks need (set by the activity and view models). */
    fun bind(context: Context) {
        app = context.applicationContext
    }

    private fun context(): Context = app ?: error("Storage guard is not ready")

    /**
     * A `file:` path: Reze's own files (received copies, exports in its cache)
     * are fine when the path both reads and resolves inside its storage; a path
     * that only resolves there through a symlink is the attack, and system
     * paths are refused.
     */
    private fun checkPath(uri: Uri): Boolean {
        if (!uri.scheme.equals("file", ignoreCase = true)) return false
        val context = context()
        val path = uri.path?.takeIf { it.isNotBlank() && '\u0000' !in it } ?: throw SecurityException("Invalid file path")
        val file = File(path)
        val lexical = file.absoluteFile.toPath().normalize().toString()
        val canonical = runCatching { file.canonicalPath }.getOrElse { throw SecurityException("File path could not be resolved") }
        if (ExternalDocumentEntryGuard.isAppOwnPath(context, lexical) && ExternalDocumentEntryGuard.isAppOwnPath(context, canonical)) return true
        if (ExternalDocumentEntryGuard.isForbiddenExternalPath(context, lexical) || ExternalDocumentEntryGuard.isForbiddenExternalPath(context, canonical)) {
            throw SecurityException("App-private paths cannot be opened")
        }
        return false
    }

    private fun verified(uri: Uri, descriptor: ParcelFileDescriptor): ParcelFileDescriptor {
        try {
            ExternalDocumentEntryGuard.verifyDescriptor(context(), uri, descriptor)
        } catch (error: Throwable) {
            runCatching { descriptor.close() }
            throw if (error is SecurityException) error else SecurityException(error.message ?: "App-private paths cannot be opened")
        }
        return descriptor
    }

    fun descriptor(resolver: ContentResolver, uri: Uri, mode: String): ParcelFileDescriptor? {
        if (checkPath(uri)) return resolver.openFileDescriptor(uri, mode)
        if ('w' in mode || 't' in mode) {
            // Where an existing file really is, checked read-only before the
            // write mode (which may truncate) opens it.
            runCatching { resolver.openFileDescriptor(uri, "r") }.getOrNull()?.let { verified(uri, it).close() }
        }
        return resolver.openFileDescriptor(uri, mode)?.let { verified(uri, it) }
    }

    /**
     * A provider that only streams (no file descriptor) reads and writes in
     * its own process, so it cannot reach Reze's files; those streams pass.
     */
    private fun streamOnly(uri: Uri) = uri.scheme.equals("content", ignoreCase = true)

    fun input(resolver: ContentResolver, uri: Uri): InputStream? {
        if (checkPath(uri)) return resolver.openInputStream(uri)
        val descriptor = try {
            resolver.openFileDescriptor(uri, "r")
        } catch (error: SecurityException) {
            throw error
        } catch (_: Exception) {
            null
        } ?: return if (streamOnly(uri)) resolver.openInputStream(uri) else null
        return ParcelFileDescriptor.AutoCloseInputStream(verified(uri, descriptor))
    }

    fun output(resolver: ContentResolver, uri: Uri, mode: String): OutputStream? {
        if (checkPath(uri)) return resolver.openOutputStream(uri, mode)
        val descriptor = try {
            descriptor(resolver, uri, mode)
        } catch (error: SecurityException) {
            throw error
        } catch (_: Exception) {
            null
        } ?: return if (streamOnly(uri)) resolver.openOutputStream(uri, mode) else null
        return ParcelFileDescriptor.AutoCloseOutputStream(descriptor)
    }
}

internal fun ContentResolver.openGuardedInputStream(uri: Uri): InputStream? = GuardedIo.input(this, uri)
internal fun ContentResolver.openGuardedOutputStream(uri: Uri, mode: String = "w"): OutputStream? = GuardedIo.output(this, uri, mode)
internal fun ContentResolver.openGuardedFileDescriptor(uri: Uri, mode: String): ParcelFileDescriptor? = GuardedIo.descriptor(this, uri, mode)
