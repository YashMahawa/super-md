package dev.supermd.studio

import androidx.compose.material3.ColorScheme
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.luminance

internal fun contrast(foreground: Color, background: Color): Float {
    val a=foreground.luminance();val b=background.luminance()
    return (maxOf(a,b)+.05f)/(minOf(a,b)+.05f)
}
// Google's Material Color Utilities TONALSPOT roles, same seeds as desktop.
internal fun accentColors(base:ColorScheme,name:String,dark:Boolean):ColorScheme {
    namedSeed(name)?.let { return seedScheme(Hct.of(it), dark) }
    return if(name=="system") base else manualAccent(name,dark)
}
