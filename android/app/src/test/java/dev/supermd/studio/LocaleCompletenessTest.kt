package dev.supermd.studio

import java.io.File
import javax.xml.parsers.DocumentBuilderFactory
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.w3c.dom.Element

/**
 * Every translation has every translatable key of values/strings.xml, with
 * the same format arguments, and every plural keeps its arguments too. The
 * locale list in Settings, locales_config.xml and the resource folders agree.
 */
class LocaleCompletenessTest {
    private val res = listOf(File("src/main/res"), File("app/src/main/res")).first { it.isDirectory }
    private val format = Regex("""%(\d+\$)?[-#+ 0,(]*\d*(\.\d+)?[sdfxXc%]""")

    private fun arguments(text: String): List<String> = format.findAll(text).map { match ->
        // %d and %1$d are the same argument when a string has only one.
        match.value.replace(Regex("""^%(\d+\$)?"""), "%")
    }.filter { it != "%%" }.sorted().toList()

    private data class Entries(val strings: Map<String, String>, val plurals: Map<String, Map<String, String>>)

    private fun read(file: File, translatableOnly: Boolean): Entries {
        val document = DocumentBuilderFactory.newInstance().newDocumentBuilder().parse(file)
        val strings = LinkedHashMap<String, String>()
        val plurals = LinkedHashMap<String, Map<String, String>>()
        val nodes = document.documentElement.childNodes
        for (index in 0 until nodes.length) {
            val node = nodes.item(index) as? Element ?: continue
            if (translatableOnly && node.getAttribute("translatable") == "false") continue
            when (node.tagName) {
                "string" -> strings[node.getAttribute("name")] = node.textContent
                "plurals" -> {
                    val items = node.getElementsByTagName("item")
                    plurals[node.getAttribute("name")] = (0 until items.length).associate {
                        val item = items.item(it) as Element
                        item.getAttribute("quantity") to item.textContent
                    }
                }
            }
        }
        return Entries(strings, plurals)
    }

    private val localeFolders: List<File> get() = res.listFiles { file -> file.isDirectory && file.name.startsWith("values-") && File(file, "strings.xml").isFile }!!.sortedBy { it.name }

    @Test fun everyLocaleHasEveryKeyWithMatchingArguments() {
        val english = read(File(res, "values/strings.xml"), translatableOnly = true)
        assertTrue(english.strings.size > 300)
        val problems = ArrayList<String>()
        assertEquals(19, localeFolders.size)
        assertEquals(20, AppLanguage.languages.size)
        localeFolders.forEach { folder ->
            val translated = read(File(folder, "strings.xml"), translatableOnly = false)
            val locale = folder.name.removePrefix("values-")
            (english.strings.keys - translated.strings.keys).forEach { problems += "$locale is missing $it" }
            (translated.strings.keys - english.strings.keys).forEach { problems += "$locale has unknown key $it" }
            english.strings.forEach { (key, text) ->
                val other = translated.strings[key] ?: return@forEach
                if (arguments(other) != arguments(text)) problems += "$locale/$key arguments ${arguments(other)} != ${arguments(text)}"
                if (other.isBlank()) problems += "$locale/$key is blank"
            }
            english.plurals.forEach { (key, items) ->
                val other = translated.plurals[key]
                if (other == null) { problems += "$locale is missing plurals $key"; return@forEach }
                if ("other" !in other) problems += "$locale/$key has no 'other' quantity"
                val expected = arguments(items.getValue("other"))
                other.forEach { (quantity, text) ->
                    // A language may spell out "one" ("un fichier"); it must not add arguments.
                    val found = arguments(text)
                    if (found != expected && !(quantity in setOf("one", "zero", "two") && found.isEmpty())) problems += "$locale/$key[$quantity] arguments $found != $expected"
                }
            }
        }
        assertTrue(problems.joinToString("\n"), problems.isEmpty())
    }

    @Test fun localeListsAgree() {
        val configured = Regex("""android:name="([^"]+)"""").findAll(File(res, "xml/locales_config.xml").readText()).map { it.groupValues[1] }.toSet()
        val offered = AppLanguage.languages.map { it.first }.toSet()
        assertEquals(configured, offered)
        val folders = localeFolders.map { folder ->
            folder.name.removePrefix("values-").let { if (it == "in") "id" else it.replace("-r", "-") }
        }.toSet() + "en"
        assertEquals(offered, folders)
    }

    @Test fun matchesSystemLocalesToSupportedTags() {
        assertEquals("de", AppLanguage.match(java.util.Locale.forLanguageTag("de-AT")))
        assertEquals("en", AppLanguage.match(java.util.Locale.forLanguageTag("en-GB")))
        assertEquals("id", AppLanguage.match(java.util.Locale("in", "ID")))
        assertEquals("zh-TW", AppLanguage.match(java.util.Locale.forLanguageTag("zh-Hant-HK")))
        assertEquals("zh-CN", AppLanguage.match(java.util.Locale.forLanguageTag("zh-SG")))
        assertEquals("pt-BR", AppLanguage.match(java.util.Locale.forLanguageTag("pt-PT")))
        assertEquals("ar", AppLanguage.match(java.util.Locale.forLanguageTag("ar-EG")))
    }
}
