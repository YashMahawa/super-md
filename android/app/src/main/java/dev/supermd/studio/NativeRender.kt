package dev.supermd.studio

import android.content.ComponentCallbacks2
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.util.LruCache
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.sync.Semaphore
import kotlinx.coroutines.sync.withPermit
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject
import java.io.InputStream
import java.nio.ByteBuffer

/** The shared Rust core (smd-core): document blocks, maths and diagrams. */
internal object NativeRender {
    init { System.loadLibrary("smd_core") }
    @JvmStatic external fun document(markdown: String): String
    @JvmStatic external fun exportObsidian(markdown: String, name: String, paths: String, output: String): String
    @JvmStatic external fun live(markdown: String): String
    @JvmStatic external fun formulas(snippets: String, pxPerPt: Float, ink: String): ByteArray
    @JvmStatic external fun picture(source: String, mermaid: Boolean, dark: Boolean, width: Float, density: Float): ByteArray
    /** An agent document operation on [content]: `{"result": …}` or `{"error": "…"}`. */
    @JvmStatic external fun agent(request: String, content: String): String
    /** An editing transform of the shared core (`android_native::edit_json`); offsets are UTF-16. */
    @JvmStatic external fun edit(request: String): String
    /** A GIF's `[width, height, frames]`, or an empty array when it is not a well-formed GIF. */
    @JvmStatic external fun gifFrames(bytes: ByteArray): IntArray
}

/** A drawn picture; [baseline] is pixels from the top (maths only). */
internal class Drawn(val bitmap: Bitmap, val baseline: Float, val sharp: Float = 1f) {
    /** Layout size: a formula drawn [sharp] times finer for a zoomed page keeps its size. */
    val width get() = bitmap.width / sharp
    val height get() = bitmap.height / sharp
    val base get() = baseline / sharp
}

/**
 * Every bitmap the reader shows, in one LRU bounded to 1/8 of the heap and
 * drawn on two worker threads, so scrolling a long note never grows memory
 * and the main thread never decodes or typesets.
 */
internal object Pictures {
    private val cache = object : LruCache<String, Drawn>((Runtime.getRuntime().maxMemory() / 8).toInt()) {
        override fun sizeOf(key: String, value: Drawn) = value.bitmap.allocationByteCount
    }
    /** Pixels per CSS pixel: diagrams and SVGs show at their natural size. */
    private val density = android.content.res.Resources.getSystem().displayMetrics.density
    @OptIn(kotlinx.coroutines.ExperimentalCoroutinesApi::class)
    private val worker = Dispatchers.Default.limitedParallelism(2)

    private val typeset = Semaphore(1)

    fun cached(key: String): Drawn? = cache.get(key)

    fun store(key: String, drawn: Drawn) { cache.put(key, drawn) }

    /** Drops every drawn picture (a note closed: the open ones redraw what they show). */
    fun evictAll() = cache.evictAll()

    fun trim(level: Int) {
        if (level >= ComponentCallbacks2.TRIM_MEMORY_BACKGROUND) cache.evictAll()
        else if (level >= ComponentCallbacks2.TRIM_MEMORY_RUNNING_LOW) cache.trimToSize(cache.maxSize() / 2)
    }

    /** Device pixels per typesetting point: formulas are set at 18 pt and
     *  shown 1.19× the body size, as KaTeX's 1.21em in the Qt reader. */
    fun mathScale(emPx: Float) = emPx / 18f * 1.19f

    fun mathKey(tex: String, display: Boolean, pxPerPt: Float, ink: Int) = "m|$display|$pxPerPt|$ink|$tex"

    /** Typesets the uncached formulas of one block in a single engine run. */
    suspend fun formulas(items: List<Pair<String, Boolean>>, pxPerPt: Float, ink: Int): List<Drawn?> {
        val keys = items.map { (tex, display) -> mathKey(tex, display, pxPerPt, ink) }
        val pictures = arrayOfNulls<Drawn>(items.size)
        val color = "#%06x".format(ink and 0xffffff)
        for (positions in items.indices.chunked(16)) {
            withContext(worker) {
                typeset.withPermit {
                    val missing = positions.filter { cache.get(keys[it]) == null }.distinctBy { keys[it] }
                    if (missing.isNotEmpty()) {
                        fun draw(indices: List<Int>): List<Drawn?> {
                            val snippets = JSONArray(indices.map { JSONObject().put("tex", items[it].first).put("display", items[it].second) })
                            return unpack(NativeRender.formulas(snippets.toString(), pxPerPt, color))
                        }
                        val batch = draw(missing)
                        ensureActive()
                        missing.forEachIndexed { slot, position ->
                            val picture = batch.getOrNull(slot) ?: if (missing.size > 1) draw(listOf(position)).firstOrNull() else null
                            ensureActive()
                            if (picture != null) cache.put(keys[position], picture)
                        }
                    }
                    positions.forEach { pictures[it] = cache.get(keys[it]) }
                }
            }
        }
        return pictures.asList()
    }

    /** A Mermaid diagram or SVG source, fitted to [width] pixels. */
    suspend fun vector(source: String, mermaid: Boolean, dark: Boolean, width: Int): Drawn? {
        val key = "v|$mermaid|$dark|$width|${source.hashCode()}|${source.length}"
        cache.get(key)?.let { return it }
        return withContext(worker) {
            unpack(NativeRender.picture(source, mermaid, dark, width.toFloat(), density)).firstOrNull()?.also { cache.put(key, it) }
        }
    }

    /** A note picture, decoded no larger than [width] pixels across. */
    suspend fun image(key: String, width: Int, svg: Boolean, open: () -> InputStream): Drawn? {
        val sized = "i|$width|$key"
        cache.get(sized)?.let { return it }
        return withContext(worker) {
            val drawn = if (svg) {
                val text = open().use { it.readBytes().toString(Charsets.UTF_8) }
                unpack(NativeRender.picture(text, false, false, width.toFloat(), density)).firstOrNull()
            } else {
                val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
                open().use { BitmapFactory.decodeStream(it, null, bounds) }
                var sample = 1
                while (bounds.outWidth / (sample * 2) >= width) sample *= 2
                // Never hold more than 16 MiB for one picture, whatever its size.
                while (bounds.outWidth.toLong() * bounds.outHeight * 4 / (sample.toLong() * sample) > 16L shl 20) sample *= 2
                val options = BitmapFactory.Options().apply { inSampleSize = sample }
                open().use { BitmapFactory.decodeStream(it, null, options) }?.let { Drawn(it, 0f) }
            }
            drawn?.also { cache.put(sized, it) }
        }
    }

    /**
     * A Mermaid diagram or SVG drawn for the full-screen viewer, up to
     * [maxSide] pixels across and never cached: it is freed with the viewer.
     */
    suspend fun viewerVector(source: String, mermaid: Boolean, dark: Boolean, maxSide: Int): Drawn? = withContext(worker) {
        unpackOne(NativeRender.picture(source, mermaid, dark, maxSide.toFloat(), 8f))
    }

    fun unpackOne(bytes: ByteArray): Drawn? = unpack(bytes).firstOrNull()

    /** Reads `[width, height, baseline]` headers and premultiplied RGBA rows. */
    private fun unpack(bytes: ByteArray): List<Drawn?> {
        val buffer = ByteBuffer.wrap(bytes)
        val out = ArrayList<Drawn?>()
        while (buffer.remaining() >= 12) {
            val width = buffer.int
            val height = buffer.int
            val baseline = Float.fromBits(buffer.int)
            val length = width * height * 4
            if (length == 0 || buffer.remaining() < length) { out.add(null); continue }
            val bitmap = Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888)
            bitmap.copyPixelsFromBuffer(ByteBuffer.wrap(bytes, buffer.position(), length))
            buffer.position(buffer.position() + length)
            out.add(Drawn(bitmap, baseline))
        }
        return out
    }
}
