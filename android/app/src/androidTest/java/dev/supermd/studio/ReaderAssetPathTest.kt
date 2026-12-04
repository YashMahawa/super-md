package dev.supermd.studio

import androidx.test.core.app.ApplicationProvider
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Test
import org.junit.runner.RunWith
import java.io.File
import java.io.IOException
import java.util.UUID

@RunWith(AndroidJUnit4::class)
class ReaderAssetPathTest {
    @Test fun relativePathRejectsTraversalAndEncodedSeparators() {
        assertEquals(listOf("notes", "images", "photo.png"), readerAssetPathParts("notes", "images/photo.png"))
        assertEquals(listOf("notes", "photo.png"), readerAssetPathParts("notes/images", "../photo.png"))
        assertThrows(IllegalStateException::class.java) { readerAssetPathParts("", "../outside.png") }
        assertThrows(IllegalArgumentException::class.java) { readerAssetPathParts("", "images%2f..%2foutside.png") }
        assertThrows(IllegalArgumentException::class.java) { readerAssetPathParts("", "images%5coutside.png") }
        assertThrows(IllegalArgumentException::class.java) { readerAssetPathParts("", "/etc/passwd") }
        assertThrows(IllegalArgumentException::class.java) { readerAssetPathParts("", "//cdn.example/photo.png") }
        assertThrows(IllegalArgumentException::class.java) { readerAssetPathParts("", "file:///etc/passwd") }
        assertThrows(IllegalArgumentException::class.java) { readerAssetPathParts("", "content://media/external/images/1") }
        assertThrows(IllegalArgumentException::class.java) { readerAssetPathParts("", "images/photo\u0000.png") }
        assertThrows(IllegalArgumentException::class.java) { readerAssetPathParts("", "images/photo%00.png") }
    }

    @Test fun importedSymlinkCannotEscapeAttachmentRootAndMimeIsAllowlisted() {
        val app = ApplicationProvider.getApplicationContext<android.app.Application>()
        val storage = MediaStorage(app)
        val id = UUID.randomUUID().toString()
        val source = "assets/import-$id.png"
        val outside = File(app.cacheDir, "outside-$id.png").apply { writeBytes(byteArrayOf(1, 2, 3)) }
        val link = File(app.filesDir, "attachments/import-$id.png")
        try {
            try {
                java.nio.file.Files.createSymbolicLink(link.toPath(), outside.toPath())
            } catch (_: UnsupportedOperationException) {
                return // The filesystem does not support symlinks on this device.
            } catch (_: IOException) {
                return
            }
            assertNull(storage.local(source, null))
            assertThrows(IllegalArgumentException::class.java) { storage.localTarget(source, null) }
            assertEquals("image/png", storage.imageMime("photo.png", "image/png"))
            assertThrows(IllegalArgumentException::class.java) { storage.imageMime("photo.png", "image/x-unknown") }
            assertThrows(IllegalStateException::class.java) { storage.imageMime("photo.unknown", null) }
        } finally {
            link.delete()
            outside.delete()
        }
    }


}
