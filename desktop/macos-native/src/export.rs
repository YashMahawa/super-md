//! Export through the shared engine bundled beside the app (Contents/MacOS),
//! as the Linux and Windows apps do: PDF, Obsidian ZIP and portable Reze.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub enum Format {
    Pdf { options: String },
    Obsidian,
    Portable,
}

impl Format {
    pub fn extension(&self) -> &'static str {
        match self {
            Self::Pdf { .. } => "pdf",
            Self::Obsidian => "zip",
            Self::Portable => "reze",
        }
    }
}

pub fn engine() -> Option<PathBuf> {
    std::env::var_os("SUPERMD_ENGINE_PATH")
        .map(PathBuf::from)
        .or_else(|| std::env::current_exe().ok().map(|exe| exe.with_file_name("smd-engine")))
        .filter(|path| path.is_file())
}

/// Run the engine into a temporary file beside `output`, then move it into place.
pub fn run(source: &Path, output: &Path, format: &Format) -> anyhow::Result<()> {
    let engine = engine().ok_or_else(|| anyhow::anyhow!("The shared engine is missing from Reze.app."))?;
    let folder = output.parent().unwrap_or(Path::new("."));
    let staging = folder.join(format!(".reze-export-{}.{}", std::process::id(), format.extension()));
    let mut command = Command::new(engine);
    match format {
        Format::Pdf { options } => {
            command.arg("export").arg(source).arg(&staging).arg("--options").arg(options);
        }
        Format::Obsidian => {
            command.arg("obsidian").arg(&staging).arg(source);
        }
        Format::Portable => {
            command.arg("pack").arg(source).arg(&staging);
        }
    }
    let result = command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).output()?;
    if !result.status.success() {
        let _ = std::fs::remove_file(&staging);
        let message = String::from_utf8_lossy(&result.stderr);
        anyhow::bail!("{}", message.lines().last().unwrap_or("The export failed."));
    }
    std::fs::rename(&staging, output)?;
    Ok(())
}

pub const SIZES: [(&str, &str); 11] = [
    ("a4", "A4"), ("a3", "A3"), ("a5", "A5"), ("a6", "A6"), ("iso-b4", "B4 (ISO)"),
    ("iso-b5", "B5 (ISO)"), ("iso-b6", "B6 (ISO)"), ("letter", "Letter"), ("legal", "Legal"),
    ("tabloid", "Tabloid"), ("executive", "Executive"),
];
