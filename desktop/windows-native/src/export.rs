use anyhow::{bail, Context, Result};
use std::io::{Read, Seek};
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub enum Format {
    Pdf { light_accent: Option<String>, options: Option<String> },
    Obsidian,
    /// One editable .reze file with the note's images inside.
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

pub fn run(source: PathBuf, output: PathBuf, format: Format) -> Result<()> {
    let engine =
        crate::engine_path().context("The shared engine is missing beside the Windows app.")?;
    let parent = output.parent().context("Missing output folder")?;
    let mut staging = tempfile::NamedTempFile::new_in(parent)?;
    let scratch = tempfile::tempdir_in(parent)?;
    let generated = scratch
        .path()
        .join(format!("export.{}", format.extension()));
    let mut command = Command::new(engine);
    match format {
        Format::Pdf { light_accent, options } => {
            command.arg("export").arg(source).arg(&generated);
            if let Some(options) = options {
                command.arg("--options").arg(options);
            }
            if let Some(accent) = light_accent {
                command.arg("--theme-accent").arg(accent);
            }
        }
        Format::Obsidian => {
            command.arg("obsidian").arg(&generated).arg(source);
        }
        Format::Portable => {
            command.arg("pack").arg(source).arg(&generated);
        }
    }
    let mut log = tempfile::tempfile_in(scratch.path())?;
    let mut child = command
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(log.try_clone()?)
        .spawn()?;
    let deadline = Instant::now() + Duration::from_secs(120);
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(100)),
            result => {
                let _ = child.kill();
                let _ = child.wait();
                result?;
                bail!("The export timed out.");
            }
        }
    };
    if !status.success() {
        log.rewind()?;
        let mut bytes = Vec::new();
        log.take(8_192).read_to_end(&mut bytes)?;
        let message = String::from_utf8_lossy(&bytes);
        bail!("Export failed. {}", message.trim());
    }
    std::io::copy(&mut std::fs::File::open(generated)?, &mut staging)?;
    staging.as_file().sync_all()?;
    staging.persist_noclobber(output)?;
    Ok(())
}
