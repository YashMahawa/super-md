package dev.supermd.studio

import org.json.JSONArray

internal fun markdownImageSourcesJson(markdown: String): String = try {
    PdfEngine.imageSources(markdown)
} catch (_: UnsatisfiedLinkError) {
    fallbackMarkdownImageSourcesJson(markdown)
} catch (_: NoClassDefFoundError) {
    fallbackMarkdownImageSourcesJson(markdown)
}

private fun fallbackMarkdownImageSourcesJson(markdown: String): String {
    val result = JSONArray()
    val pattern = Regex("""!\[(?:\\.|[^\]])*]\(\s*(?:<([^>\r\n]+)>|([^\s)\r\n]+))(?:\s+(?:"[^"]*"|'[^']*'))?\s*\)""")
    pattern.findAll(markdown).forEach { match ->
        val source = (match.groupValues[1].ifEmpty { match.groupValues[2] }).trim()
        if (source.isNotEmpty()) result.put(source)
    }
    return result.toString()
}

object PdfEngine {
    init { System.loadLibrary("smd_core") }
    @JvmStatic external fun export(markdown: String, options: String, assets: String, output: String): String
    @JvmStatic external fun imageSources(markdown: String): String
    @JvmStatic external fun fontFamilies(path: String): String
    @JvmStatic external fun validateTheme(input:String):String
}

/** Match GTK's PDF accent adjustment for light paper, including dark themes. */
internal fun themedPdfOptions(options: String, primary: Int): String {
    val pdf = org.json.JSONObject(options)
    val r = (primary shr 16 and 0xff) / 255.0
    val g = (primary shr 8 and 0xff) / 255.0
    val b = (primary and 0xff) / 255.0
    val brightness = 0.2126 * r + 0.7152 * g + 0.0722 * b
    val scale = if (brightness > 0.45) 0.45 / brightness else 1.0
    val accent = listOf(r, g, b).joinToString(separator = "", prefix = "#") {
        kotlin.math.round(it * scale * 255).toInt().toString(16).padStart(2, '0')
    }
    return pdf.put("themeAccent", accent).toString()
}
