use std::fs;
use std::path::{Path, PathBuf};

pub struct Entry {
    pub path: PathBuf,
    pub children: Vec<Entry>,
}

pub fn note_path(path: &Path) -> bool {
    path.extension().is_some_and(|ext| {
        ["md", "markdown", "fmd", "reze", "smd"]
            .iter()
            .any(|suffix| ext.eq_ignore_ascii_case(suffix))
    })
}

impl Entry {
    pub fn scan(root: PathBuf, cancelled: impl Fn() -> bool) -> Self {
        let mut budget = 20_000;
        let children = walk(&root, &mut budget, 0, &cancelled);
        Self {
            path: root,
            children,
        }
    }
}

fn walk(
    root: &Path,
    budget: &mut usize,
    depth: usize,
    cancelled: &impl Fn() -> bool,
) -> Vec<Entry> {
    if depth > 64 || *budget == 0 || cancelled() {
        return Vec::new();
    }
    let Ok(dir) = fs::read_dir(root) else {
        return Vec::new();
    };
    let mut folders = Vec::new();
    let mut notes = Vec::new();
    for entry in dir.flatten() {
        if *budget == 0 || cancelled() {
            break;
        }
        *budget -= 1;
        let name = entry.file_name();
        let path = entry.path();
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() {
            let name = name.to_string_lossy();
            if name.starts_with('.')
                || matches!(name.as_ref(), "target" | "node_modules" | "__pycache__")
            {
                continue;
            }
            // Windows junctions can report themselves as directory entries.
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                if entry
                    .metadata()
                    .is_ok_and(|md| md.file_attributes() & 0x400 != 0)
                {
                    continue;
                }
            }
            let children = walk(&path, budget, depth + 1, cancelled);
            if !children.is_empty() {
                folders.push(Entry { path, children });
            }
        } else if kind.is_file() && note_path(&path) {
            notes.push(Entry {
                path,
                children: Vec::new(),
            });
        }
    }
    folders.sort_by(|a, b| a.path.cmp(&b.path));
    notes.sort_by(|a, b| a.path.cmp(&b.path));
    folders.extend(notes);
    folders
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hides_asset_only_directories_and_keeps_ancestors_of_notes() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        fs::create_dir_all(root.join("a/b")).unwrap();
        fs::create_dir(root.join("assets")).unwrap();
        fs::write(root.join("a/b/Study.SMD"), "").unwrap();
        fs::write(root.join("assets/image.svg"), "").unwrap();
        let workspace = Entry::scan(root.to_owned(), || false);
        assert_eq!(workspace.children.len(), 1);
        assert_eq!(
            workspace.children[0].children[0].children[0].path,
            root.join("a/b/Study.SMD")
        );
    }
}
