package dev.supermd.studio

import android.content.Context
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import java.io.File
import java.net.HttpURLConnection
import java.net.URL

/**
 * YouTube card thumbnails: fetched once from i.ytimg.com (the only remote
 * request a note makes, and only with Settings › Load web previews on),
 * kept in the cache directory and drawn through the shared picture cache.
 */
internal object YouTubeThumbnails {
    private const val MAX_BYTES = 2L shl 20
    private const val PREFERENCE = "webPreviews"
    private val ID = Regex("^[A-Za-z0-9_-]{6,20}$")
    private val previews = androidx.compose.runtime.mutableStateOf<Boolean?>(null)

    /** Settings › Load web previews (on by default); cards read it, so a change shows at once. */
    fun enabled(context: Context): Boolean =
        previews.value ?: context.getSharedPreferences("studio", 0).getBoolean(PREFERENCE, true).also { previews.value = it }

    fun setEnabled(context: Context, on: Boolean) {
        previews.value = on
        context.getSharedPreferences("studio", 0).edit().putBoolean(PREFERENCE, on).apply()
    }

    suspend fun load(context: Context, id: String, width: Int): Drawn? {
        if (!ID.matches(id) || !enabled(context)) return null
        val file = withContext(Dispatchers.IO) { fetch(context, id) } ?: return null
        return runCatching { Pictures.image("yt-$id-${file.length()}", width, false) { file.inputStream() } }.getOrNull()
    }

    private fun fetch(context: Context, id: String): File? {
        val dir = File(context.cacheDir, "youtube").apply { mkdirs() }
        val file = File(dir, "$id.jpg")
        if (file.length() > 0) return file
        return runCatching {
            val connection = URL("https://i.ytimg.com/vi/$id/hqdefault.jpg").openConnection() as HttpURLConnection
            connection.connectTimeout = 8000; connection.readTimeout = 8000
            connection.instanceFollowRedirects = false
            try {
                if (connection.responseCode != 200 || connection.contentLengthLong > MAX_BYTES) return null
                val partial = File(dir, "$id.part")
                connection.inputStream.use { input ->
                    partial.outputStream().use { output ->
                        val buffer = ByteArray(16 * 1024); var total = 0L
                        while (true) {
                            val read = input.read(buffer); if (read < 0) break
                            total += read; if (total > MAX_BYTES) { partial.delete(); return null }
                            output.write(buffer, 0, read)
                        }
                    }
                }
                if (partial.renameTo(file)) file else null
            } finally { connection.disconnect() }
        }.getOrNull()
    }
}
