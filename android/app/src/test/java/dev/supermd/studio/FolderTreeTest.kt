package dev.supermd.studio

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class FolderTreeTest {
    private fun note(relative: String) = FileEntry(relative.substringAfterLast('/'), "content://n/$relative", false, relative)
    private fun dir(relative: String) = FileEntry(relative.substringAfterLast('/'), "content://d/$relative", true, relative)

    private val tree = FolderTree.of("tree", listOf(note("a.md"), note("Physics/waves.smd"), note("Physics/Optics/lens.md"), note("Maths/Deep/Deeper/x.fmd")), 100)

    @Test fun foldersWithANoteAtAnyDepthShowOthersHide() {
        assertTrue(tree.shows("Physics"))
        assertTrue(tree.shows("Physics/Optics"))
        assertTrue(tree.shows("Maths"))
        assertTrue(tree.shows("Maths/Deep/Deeper"))
        assertFalse(tree.shows("Pictures"))
        assertFalse(tree.shows("Physics/Data"))
    }

    @Test fun anIncompleteWalkNeverHidesAFolder() {
        val partial = FolderTree.of("tree", listOf(note("a.md")), 1)
        assertFalse(partial.complete)
        assertTrue(partial.shows("Anything"))
    }

    @Test fun expandedFoldersInlineTheirChildrenFoldersFirst() {
        val top = listOf(dir("Maths"), dir("Physics"), dir("Pictures"), note("a.md"))
        val rows = folderRows(top, tree, setOf("Physics", "Physics/Optics"))
        assertEquals(listOf("Maths" to 0, "Physics" to 0, "Physics/Optics" to 1, "Physics/Optics/lens.md" to 2, "Physics/waves.smd" to 1, "a.md" to 0),
            rows.map { it.entry.relative to it.depth })
        assertTrue(rows[1].expanded)
        assertFalse(rows[0].expanded)
    }

    @Test fun withoutAWalkEveryEntryShowsCollapsed() {
        val top = listOf(dir("Pictures"), note("a.md"))
        assertEquals(top, folderRows(top, null, setOf("Pictures")).map { it.entry })
    }
}

class FolderTreeTextOnlyTest {
    @Test fun aFolderWithOnlyTextFilesHides() {
        val tree = FolderTree.of("t", listOf(FileEntry("readme.txt", "u", false, "Empty/Deeper/readme.txt")), 100)
        assertFalse(tree.shows("Empty"))
        assertFalse(tree.shows("Empty/Deeper"))
    }
}
