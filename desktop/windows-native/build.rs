use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

fn main() {
    embed_manifest();
    let root = Path::new("../../docs/skills/super-md");
    println!("cargo:rerun-if-changed={}", root.display());
    let output = PathBuf::from(std::env::var_os("OUT_DIR").expect("Cargo output directory"));
    let file =
        std::fs::File::create(output.join("super-md-skill.zip")).expect("create the skill archive");
    let mut archive = zip::ZipWriter::new(BufWriter::new(file));
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .unix_permissions(0o644);
    let mut files = Vec::new();
    enumerate(root, &mut files).expect("read the Super MD skill");
    files.sort_unstable();
    for path in files {
        let name = path
            .strip_prefix(root)
            .unwrap()
            .to_str()
            .unwrap()
            .replace('\\', "/");
        archive
            .start_file(format!("super-md/{name}"), options)
            .expect("write a skill entry");
        archive
            .write_all(&std::fs::read(path).expect("read the skill entry"))
            .expect("archive the skill entry");
    }
    archive.finish().expect("finish the skill archive");
}

fn enumerate(directory: &Path, files: &mut Vec<PathBuf>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(directory)? {
        let entry = entry?;
        let name = entry.file_name();
        if name.to_string_lossy().starts_with('.') || name == "local-preferences.md" {
            continue;
        }
        let kind = entry.file_type()?;
        if kind.is_dir() {
            enumerate(&entry.path(), files)?;
        } else if kind.is_file() {
            files.push(entry.path());
        }
    }
    Ok(())
}

fn embed_manifest() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    println!("cargo:rerun-if-changed=supermd.manifest");
    println!("cargo:rerun-if-changed=supermd.rc");
    println!("cargo:rerun-if-changed=reze.ico");
    let base = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap());
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg-bin=supermd-windows=/MANIFEST:EMBED");
        println!(
            "cargo:rustc-link-arg-bin=supermd-windows=/MANIFESTINPUT:{}",
            base.join("supermd.manifest").display()
        );
        return;
    }
    let target = std::env::var("TARGET").expect("target triple");
    let compiler = format!("{}-w64-mingw32-windres", target.split('-').next().unwrap());
    let output = PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("supermd-manifest.o");
    let status = std::process::Command::new(&compiler)
        .current_dir(base)
        .args([
            "--input",
            "supermd.rc",
            "--output-format",
            "coff",
            "--output",
        ])
        .arg(&output)
        .status()
        .unwrap_or_else(|error| panic!("run {compiler}: {error}"));
    assert!(
        status.success(),
        "compile the Windows manifest, icon and version resources"
    );
    println!(
        "cargo:rustc-link-arg-bin=supermd-windows={}",
        output.display()
    );
}
