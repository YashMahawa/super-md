package dev.supermd.studio

import android.app.LocaleManager
import android.content.Context
import android.content.res.Configuration
import android.os.Build
import android.os.LocaleList
import java.util.Locale

/**
 * Per-app language. Android 13+ keeps the choice itself (LocaleManager, also
 * shown in the system's per-app language settings); older versions keep it
 * here and every activity and the workspace read their strings through a
 * context configured for it. An empty tag follows the system language.
 */
internal object AppLanguage {
    /** BCP 47 tag to the language's own name, in Settings order. */
    val languages: List<Pair<String, String>> = listOf(
        "en" to "English",
        "ar" to "العربية",
        "bn" to "বাংলা",
        "de" to "Deutsch",
        "es" to "Español",
        "fr" to "Français",
        "hi" to "हिन्दी",
        "id" to "Bahasa Indonesia",
        "it" to "Italiano",
        "ja" to "日本語",
        "ko" to "한국어",
        "nl" to "Nederlands",
        "pl" to "Polski",
        "pt-BR" to "Português (Brasil)",
        "ru" to "Русский",
        "tr" to "Türkçe",
        "uk" to "Українська",
        "vi" to "Tiếng Việt",
        "zh-CN" to "简体中文",
        "zh-TW" to "繁體中文",
    )

    private const val PREFS = "studio-language"
    private const val KEY = "tag"

    /** The chosen tag, or "" for the system language. */
    fun current(context: Context): String {
        if (Build.VERSION.SDK_INT >= 33) {
            val locales = context.getSystemService(LocaleManager::class.java)?.applicationLocales ?: return ""
            if (locales.isEmpty) return ""
            return match(locales[0])
        }
        return context.getSharedPreferences(PREFS, 0).getString(KEY, "").orEmpty()
    }

    /** The supported tag for [locale] (Indonesian may arrive as the legacy "in"). */
    internal fun match(locale: Locale): String {
        val tag = locale.toLanguageTag()
        languages.firstOrNull { it.first.equals(tag, ignoreCase = true) }?.let { return it.first }
        val language = if (locale.language == "in") "id" else locale.language
        if (language == "zh") return if (locale.country in setOf("TW", "HK", "MO") || locale.script == "Hant") "zh-TW" else "zh-CN"
        if (language == "pt") return "pt-BR"
        return languages.firstOrNull { it.first == language }?.first ?: tag
    }

    /**
     * Switches the app language. Android 13+ recreates every activity itself;
     * on older versions the caller recreates its activity.
     */
    fun set(context: Context, tag: String) {
        if (Build.VERSION.SDK_INT >= 33) {
            context.getSystemService(LocaleManager::class.java)?.applicationLocales =
                if (tag.isEmpty()) LocaleList.getEmptyLocaleList() else LocaleList.forLanguageTags(tag)
        } else {
            context.getSharedPreferences(PREFS, 0).edit().putString(KEY, tag).apply()
            cached = null
        }
    }

    /** [base] configured for the chosen language before Android 13. */
    fun wrap(base: Context): Context {
        if (Build.VERSION.SDK_INT >= 33) return base
        val tag = base.getSharedPreferences(PREFS, 0).getString(KEY, "").orEmpty()
        if (tag.isEmpty()) return base
        val locale = Locale.forLanguageTag(tag)
        Locale.setDefault(locale)
        val configuration = Configuration(base.resources.configuration)
        configuration.setLocale(locale)
        configuration.setLayoutDirection(locale)
        return base.createConfigurationContext(configuration)
    }

    @Volatile private var cached: Pair<String, Context>? = null

    /** A context whose strings follow the app language, for non-UI code. */
    fun localized(context: Context): Context {
        if (Build.VERSION.SDK_INT >= 33) return context
        val tag = context.getSharedPreferences(PREFS, 0).getString(KEY, "").orEmpty()
        if (tag.isEmpty()) return context
        cached?.takeIf { it.first == tag }?.let { return it.second }
        return wrap(context.applicationContext).also { cached = tag to it }
    }
}
