package dev.supermd.studio

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class PortableImageEmbeddingTest {
    @Test fun rewritesEveryImageFormButNotLinks() {
        val markdown = "![a](pics/cat.png \"t\") and ![b](<pics/cat.png>)\n[link](pics/cat.png)\n[ref]: pics/cat.png\n<img alt=x src=\"pics/cat.png\">\n![c](pics/cat.png.bak)"
        val out = replaceImageSource(markdown, "pics/cat.png", "assets/i.png")
        assertEquals("![a](assets/i.png \"t\") and ![b](<assets/i.png>)\n[link](pics/cat.png)\n[ref]: assets/i.png\n<img alt=x src=\"assets/i.png\">\n![c](pics/cat.png.bak)", out)
    }

    @Test fun onlyLocalAndDataImagesAreEmbedded() {
        assertTrue(isEmbeddableImageSource("../images/कमल.jpg"))
        assertTrue(isEmbeddableImageSource("data:image/png;base64,AAAA"))
        assertFalse(isEmbeddableImageSource("data:text/html,hi"))
        assertFalse(isEmbeddableImageSource("https://example.com/a.png"))
        assertFalse(isEmbeddableImageSource("#anchor"))
        assertEquals("jpg", portableImageExtension("image/jpeg; q=1"))
        assertEquals(null, portableImageExtension("image/bmp"))
    }
}
