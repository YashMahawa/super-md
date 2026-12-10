package dev.supermd.studio

import android.net.Uri
import java.io.File
import java.nio.file.Files
import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment

@RunWith(RobolectricTestRunner::class)
class GuardedIoTest {
    private val app = RuntimeEnvironment.getApplication()
    private lateinit var outside: File
    private lateinit var secret: File

    @Before
    fun setUp() {
        GuardedIo.bind(app)
        outside = Files.createTempDirectory("guarded-io-outside").toFile()
        secret = File(app.filesDir, "secret.txt").apply { parentFile?.mkdirs(); writeText("private") }
    }

    @Test
    fun ordinaryOutsideFilesReadAndWrite() {
        val note = File(outside, "note.md").apply { writeText("# Note\n") }
        val uri = Uri.fromFile(note)
        assertEquals("# Note\n", app.contentResolver.openGuardedInputStream(uri)!!.use { it.readBytes().decodeToString() })
        app.contentResolver.openGuardedOutputStream(uri, "wt")!!.use { it.write("changed".toByteArray()) }
        assertEquals("changed", note.readText())
    }

    @Test
    fun appOwnFilesStillOpenByTheirOwnPath() {
        val uri = Uri.fromFile(secret)
        assertEquals("private", app.contentResolver.openGuardedInputStream(uri)!!.use { it.readBytes().decodeToString() })
    }

    @Test
    fun aSymlinkIntoPrivateStorageIsRefusedForReadAndWrite() {
        val link = File(outside, "innocent.md")
        Files.createSymbolicLink(link.toPath(), secret.toPath())
        val uri = Uri.fromFile(link)
        assertThrows(SecurityException::class.java) { app.contentResolver.openGuardedInputStream(uri) }
        assertThrows(SecurityException::class.java) { app.contentResolver.openGuardedOutputStream(uri, "wt") }
        assertEquals("private", secret.readText())
    }

    @Test
    fun systemPathsAreRefused() {
        assertThrows(SecurityException::class.java) {
            app.contentResolver.openGuardedInputStream(Uri.fromFile(File("/proc/self/environ")))
        }
    }
}
