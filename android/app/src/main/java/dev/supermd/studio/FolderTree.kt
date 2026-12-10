package dev.supermd.studio

import java.util.Locale

/**
 * What the drawer knows about the whole open folder: every note under it
 * (from one bounded walk) and so which folders hold a note at any depth.
 * [complete] is false when the walk hit its limit; folders it never reached
 * are then shown, not hidden.
 */
internal data class FolderTree(val folder: String, val notes: List<FileEntry>, val noteDirs: Set<String>, val complete: Boolean) {
    /** Whether a folder at [relative] should show: it holds a note somewhere below, or we cannot tell. */
    fun shows(relative: String): Boolean = !complete || normalizeRelativePath(relative) in noteDirs

    /** A folder's notes and note-holding subfolders, folders first, from the walk. */
    fun children(relative: String): List<FileEntry> {
        val parent = normalizeRelativePath(relative)
        val dirs = noteDirs.filter { it.isNotEmpty() && parentOf(it) == parent }
            .map { FileEntry(it.substringAfterLast('/'), "", directory = true, relative = it) }
            .sortedBy { it.name.lowercase(Locale.ROOT) }
        val files = notes.filter { parentOf(it.relative) == parent }.sortedBy { it.name.lowercase(Locale.ROOT) }
        return dirs + files
    }

    companion object {
        fun of(folder: String, notes: List<FileEntry>, limit: Int): FolderTree {
            val dirs = HashSet<String>()
            dirs += ""
            // Only Markdown notes keep a folder visible (a .txt alone does not).
            for (note in notes) {
                if (note.name.substringAfterLast('.', "").lowercase(Locale.ROOT) !in NOTE_EXTENSIONS) continue
                var at = parentOf(normalizeRelativePath(note.relative))
                while (at.isNotEmpty() && dirs.add(at)) at = parentOf(at)
            }
            return FolderTree(folder, notes, dirs, complete = notes.size < limit)
        }

        private val NOTE_EXTENSIONS = setOf("md", "reze", "smd", "fmd", "markdown")

        private fun parentOf(relative: String) = relative.substringBeforeLast('/', "")
    }
}

/** One drawer row: an entry at an indent [depth], expanded when it is an open folder. */
internal data class FolderRow(val entry: FileEntry, val depth: Int, val expanded: Boolean)

/**
 * The drawer's rows: the listed level's entries (without empty folders),
 * with each expanded folder's children inlined beneath it, recursively.
 */
internal fun folderRows(top: List<FileEntry>, tree: FolderTree?, expanded: Set<String>, maxDepth: Int = 24): List<FolderRow> {
    val rows = ArrayList<FolderRow>()
    fun add(entries: List<FileEntry>, depth: Int) {
        for (entry in entries) {
            if (entry.directory && tree != null && !tree.shows(entry.relative)) continue
            val open = entry.directory && normalizeRelativePath(entry.relative) in expanded
            rows += FolderRow(entry, depth, open)
            if (open && tree != null && depth < maxDepth) add(tree.children(entry.relative), depth + 1)
        }
    }
    add(top, 0)
    return rows
}

/** Most notes the drawer's folder walk visits before it stops and shows every folder. */
internal const val FOLDER_TREE_LIMIT = 10_000
