//! Exercise the real agent-facing process, not a mock of the portable library.
use std::{fs, path::{Path, PathBuf}, process::{Command, Output, Stdio}, io::Write, sync::atomic::{AtomicUsize, Ordering}};
static SEQUENCE: AtomicUsize = AtomicUsize::new(0);
struct Workspace(PathBuf);
impl Workspace {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("supermd-cli-{}-{}", std::process::id(), SEQUENCE.fetch_add(1, Ordering::Relaxed)));
        fs::create_dir(&path).unwrap(); Self(path)
    }
    fn file(&self, name: &str) -> PathBuf { self.0.join(name) }
    fn run(&self, args: &[&str]) -> Output { Command::new(env!("CARGO_BIN_EXE_smd-engine")).current_dir(&self.0).args(args).output().unwrap() }
}
impl Drop for Workspace { fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); } }
fn success(output: Output) -> String {
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr)); String::from_utf8(output.stdout).unwrap()
}
fn pdf(path: &Path) { let bytes = fs::read(path).unwrap(); assert!(bytes.starts_with(b"%PDF-")); assert!(bytes.len() > 1000); }
#[test]
fn theme_validation_is_shared_with_the_native_apps() {
    for (input,valid) in [(r#"{"format":"supermd-theme","version":1,"name":"Ink"}"#,true),(r#"{"format":"supermd-theme","version":1,"name":"Ink","css":"@import url(https://example.com)"}"#,false)] {
        let mut process=Command::new(env!("CARGO_BIN_EXE_smd-engine")).arg("validate-theme").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        process.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
        let response:serde_json::Value=serde_json::from_str(&success(process.wait_with_output().unwrap())).unwrap();
        assert_eq!(response.get("theme").is_some(),valid);
    }
}
#[test]
fn text_and_portable_commands_never_dump_image_bytes() {
    let w = Workspace::new();
    let image = b"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"40\" height=\"40\"><circle cx=\"20\" cy=\"20\" r=\"15\" fill=\"blue\"/></svg>";
    fs::write(w.file("picture.svg"), image).unwrap();
    fs::write(w.file("note.md"), "# Unicode αβ\n\n![Picture](picture.svg)\n\n$E=mc^2$").unwrap();
    assert!(success(w.run(&["help"])).contains("read NOTE"));
    let doctor: serde_json::Value = serde_json::from_str(&success(w.run(&["doctor"]))).unwrap(); assert_eq!(doctor["browserPrint"], false);
    assert_eq!(success(w.run(&["read", "note.md", "--offset", "10", "--limit", "2"])), "αβ");
    success(w.run(&["pack", "note.md", "note.smd"]));
    assert!(fs::read(w.file("note.smd")).unwrap().starts_with(&[0x1f, 0x8b]));
    let read = success(w.run(&["read", "note.smd"])); assert!(read.contains("Unicode αβ")); assert!(!read.contains("base64"));
    let inspection: serde_json::Value = serde_json::from_str(&success(w.run(&["inspect", "note.smd"]))).unwrap();
    assert_eq!(inspection["format"], "supermd-smd"); assert_eq!(inspection["assets"].as_array().unwrap().len(), 1);
    let assets: serde_json::Value = serde_json::from_str(&success(w.run(&["assets", "note.smd"]))).unwrap();
    let name = assets[0]["name"].as_str().unwrap(); assert_eq!(assets[0]["bytes"], image.len());
    success(w.run(&["extract", "note.smd", name, "extracted.svg"])); assert_eq!(fs::read(w.file("extracted.svg")).unwrap(), image);
    assert!(!w.run(&["extract", "note.smd", name, "extracted.svg"]).status.success());
    success(w.run(&["export", "note.smd", "note.pdf"])); pdf(&w.file("note.pdf"));
    fs::write(w.file("legacy.smd"), "ordinary text SMD").unwrap(); assert_eq!(success(w.run(&["read", "legacy.smd"])), "ordinary text SMD");
    assert!(!w.run(&["read", "missing.md"]).status.success()); assert!(!w.run(&["unknown", "note.md"]).status.success());
}
#[test]
fn portable_recognition_uses_the_format_marker_not_the_filename() {
    let w=Workspace::new();
    for format in ["supermd-smd","supermd-fmd"] {
        // Put the marker last: JSON object ordering is not part of the format.
        let content=format!("\u{feff}{{\"markdown\":\"# Renamed note\",\"assets\":{{}},\"version\":1,\"format\":\"{format}\"}}");
        for name in ["download", "shared.txt", "shared.json", "shared.MD", "shared.SMD"] {
            fs::write(w.file(name),&content).unwrap();
            assert_eq!(success(w.run(&["read",name])),"# Renamed note");
        }
    }
    fs::write(w.file("ordinary.json"),r#"{"format":"csv","rows":[]}"#).unwrap();
    assert_eq!(success(w.run(&["read","ordinary.json"])),r#"{"format":"csv","rows":[]}"#);
    fs::write(w.file("unsupported.txt"),r##"{"format":"supermd-smd","version":99,"markdown":"# Bad","assets":{}}"##).unwrap();
    assert!(!w.run(&["read","unsupported.txt"]).status.success());
}
#[test]
fn prepared_pdf_stdin_and_invalid_requests() {
    let w = Workspace::new();
    let mut child = Command::new(env!("CARGO_BIN_EXE_smd-engine")).current_dir(&w.0).args(["export-json", "prepared.pdf"])
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(br##"{"content":"# Prepared note\n\n$$x^2+y^2=1$$","options":{"pageSize":"a5","pageNumbers":false}}"##).unwrap();
    success(child.wait_with_output().unwrap()); pdf(&w.file("prepared.pdf"));
    fs::write(w.file("invalid.smd"), r#"{"format":"supermd-smd","version":99}"#).unwrap();
    assert!(!w.run(&["inspect", "invalid.smd"]).status.success());
    assert!(!w.run(&["extract", "invalid.smd", "nope", "bad.svg"]).status.success()); assert!(!w.file("bad.svg").exists());
}

#[test]
fn malformed_streams_and_asset_paths_fail_without_overwriting_the_destination() {
    let w=Workspace::new();
    fs::write(w.file("preserved.pdf"),b"existing user file").unwrap();
    for input in [b"{\"content\":".as_slice(), &[0xff], br#"{"content":"test","options":{"fontSize":100}}"#.as_slice()] {
        let mut child=Command::new(env!("CARGO_BIN_EXE_smd-engine")).current_dir(&w.0).args(["export-json","preserved.pdf"])
            .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
        child.stdin.take().unwrap().write_all(input).unwrap();
        let output=child.wait_with_output().unwrap();assert!(!output.status.success());assert!(!output.stderr.is_empty());
        assert_eq!(fs::read(w.file("preserved.pdf")).unwrap(),b"existing user file");
    }
    fs::write(w.file("outside.md"),"![outside](../outside.svg)").unwrap();
    assert!(!w.run(&["export","outside.md","preserved.pdf"]).status.success());
    assert_eq!(fs::read(w.file("preserved.pdf")).unwrap(),b"existing user file");
}

#[test]
fn inline_data_images_export_and_pack_but_remote_images_never_download_implicitly() {
    use base64::Engine;
    let w=Workspace::new();
    let svg=b"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"20\" height=\"20\"><circle cx=\"10\" cy=\"10\" r=\"8\" fill=\"blue\"/></svg>";
    let encoded=base64::engine::general_purpose::STANDARD.encode(svg);
    fs::write(w.file("inline.md"),format!("![inline](data:image/svg+xml;base64,{encoded})")).unwrap();
    success(w.run(&["export","inline.md","inline.pdf"]));pdf(&w.file("inline.pdf"));
    success(w.run(&["pack","inline.md","inline.smd"]));
    fs::write(w.file("remote.md"),"![remote](https://example.invalid/diagram.png)").unwrap();
    let output=w.run(&["export","remote.md","remote.pdf"]);
    assert!(!output.status.success());assert!(String::from_utf8_lossy(&output.stderr).contains("explicit download"));assert!(!w.file("remote.pdf").exists());
}

#[test]
fn cli_export_normalizes_spaced_aliased_portable_and_section_wikilinks_without_corrupting_code() {
    let w = Workspace::new();
    fs::create_dir(w.file("DM Images")).unwrap();
    let svg = b"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"24\" height=\"24\"><rect width=\"24\" height=\"24\" fill=\"#386a57\"/></svg>";
    fs::write(w.file("DM Images/proof.svg"), svg).unwrap();
    let markdown = [
        "# Probability Notes",
        "",
        "Study [[Task Note]], [[Lecture 2#Bayes Law|Bayes]], [[study.smd]], [Deck](study.smd), and [[#Probability Notes|Top]].",
        "",
        "![[DM Images/proof.svg|Proof Diagram]]",
        "",
        "Keep `[[Task Note]]` and:",
        "",
        "```python",
        "grid = [[1, 0], [0, 1]]",
        "```",
    ].join("\n");
    fs::write(w.file("lecture.md"), markdown).unwrap();
    success(w.run(&["export", "lecture.md", "lecture.pdf"]));
    pdf(&w.file("lecture.pdf"));
    if let Ok(output) = Command::new("pdftotext").arg(w.file("lecture.pdf")).arg("-").output() {
        if output.status.success() {
            let extracted = String::from_utf8_lossy(&output.stdout);
            assert!(extracted.contains("Study Task Note, Bayes, study.smd, Deck, and Top."), "{extracted}");
            assert!(!extracted.contains("\\["), "{extracted}");
            assert!(extracted.contains("Keep [[Task Note]]"), "{extracted}");
            assert!(extracted.contains("grid = [[1, 0], [0, 1]]"), "{extracted}");
        }
    }
}

#[test]
fn cli_export_renders_vector_diagrams_sized_images_multiline_code_and_page_breaks() {
    let w = Workspace::new();
    let badge = b"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"120\" height=\"40\"><rect width=\"120\" height=\"40\" fill=\"#386a57\"/></svg>";
    fs::write(w.file("badge.svg"), badge).unwrap();
    fs::create_dir_all(w.file("assets")).unwrap();
    use base64::Engine;
    let plot_png = base64::engine::general_purpose::STANDARD
        .decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==")
        .unwrap();
    fs::write(w.file("assets/plot.png"), &plot_png).unwrap();
    let note = [
        "# CLI Complete Export",
        "",
        "![[badge.svg|180]]",
        "",
        "<img src=\"badge.svg\" width=\"120px\" />",
        "",
        "<img alt=\"A > B\" title='Threshold > 0' src=\"assets/plot.png\" width=\"300\">",
        "",
        "```smd-tree",
        r#"{"values":["8","4","12"]}"#,
        "```",
        "",
        "```smd-diagram",
        r#"{"width":240,"height":100,"nodes":[{"id":"a","label":"A","x":60,"y":50},{"id":"b","label":"B","x":180,"y":50}],"edges":[{"from":"a","to":"b"}]}"#,
        "```",
        "",
        "```svg",
        "<svg viewBox=\"0 0 80 30\"><rect width=\"80\" height=\"30\" fill=\"#2463b3\"/></svg>",
        "```",
        "",
        "\\newpage",
        "",
        "SECOND_CLI_PAGE",
        "",
        "```python",
        "def doc():",
        "    \"\"\"line one",
        "    line two\"\"\"",
        "    return 1",
        "```",
    ].join("\n");
    fs::write(w.file("rich.md"), note).unwrap();
    success(w.run(&["export", "rich.md", "rich.pdf"]));
    pdf(&w.file("rich.pdf"));
    let pdf_bytes = fs::read(w.file("rich.pdf")).unwrap();
    let pdf_latin1 = String::from_utf8_lossy(&pdf_bytes);
    assert!(
        pdf_latin1.contains("/Subtype /Image") || pdf_latin1.contains("/Subtype/Image"),
        "Quoted-attribute raster HTML <img> must be embedded in CLI PDF"
    );
    let page_objects: usize = [b"/Type /Page".as_slice(), b"/Type/Page".as_slice()]
        .into_iter()
        .map(|needle| {
            pdf_bytes
                .windows(needle.len())
                .enumerate()
                .filter(|(i, win)| *win == needle && !pdf_bytes.get(i + needle.len()).is_some_and(|b| b.is_ascii_alphanumeric()))
                .count()
        })
        .sum();
    assert!(page_objects >= 2, "Expected at least 2 PDF pages, got {page_objects}");
    if let Ok(out) = Command::new("pdftotext").arg(w.file("rich.pdf")).arg("-").output() {
        if cfg!(target_os = "linux") && std::env::var_os("SUPERMD_TEST_NON_POPPLER").is_none() {
            assert!(out.status.success());
        }
        if out.status.success() {
            let text = String::from_utf8_lossy(&out.stdout);
            let pages: Vec<&str> = text.split('\u{000c}').filter(|p| !p.trim().is_empty()).collect();
            assert!(pages.len() >= 2);
            let last = pages.last().unwrap();
            assert!(last.contains("SECOND_CLI_PAGE"));
            assert!(last.contains("line two"));
            assert!(!pages[0].contains("SECOND_CLI_PAGE"));
        }
    }

    fs::write(w.file("unsafe.md"), "```svg\n<svg xmlns=\"http://www.w3.org/2000/svg\"><script>alert(1)</script></svg>\n```").unwrap();
    assert!(!w.run(&["export", "unsafe.md", "unsafe.pdf"]).status.success());
    assert!(!w.file("unsafe.pdf").exists());
}

#[test]
fn unpack_extracts_markdown_and_assets_portably_and_rolls_back_on_collision_failure_or_symlink() {
    let w = Workspace::new();
    let svg_a = b"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"24\" height=\"24\"><rect width=\"24\" height=\"24\" fill=\"#386a57\"/></svg>";
    let svg_b = b"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"24\" height=\"24\"><circle cx=\"12\" cy=\"12\" r=\"9\" fill=\"#6750a4\"/></svg>";
    fs::write(w.file("first.svg"), svg_a).unwrap();
    fs::write(w.file("second.svg"), svg_b).unwrap();
    fs::write(w.file("lesson.md"), "# Lesson\n\n![First](first.svg)\n\n![Second](second.svg)\n").unwrap();
    assert!(success(w.run(&["--help"])).contains("unpack NOTE OUTPUT_DIR"));
    success(w.run(&["pack", "lesson.md", "lesson.smd"]));

    let unpacked_stdout = success(w.run(&["unpack", "lesson.smd", "unpacked"]));
    assert!(!unpacked_stdout.contains("base64"));
    let summary: serde_json::Value = serde_json::from_str(&unpacked_stdout).unwrap();
    assert_eq!(summary["assets"], 2);
    let unpacked_md = fs::read_to_string(w.file("unpacked/lesson.md")).unwrap();
    assert!(unpacked_md.contains("# Lesson"));
    assert!(unpacked_md.contains("assets/image-1.svg"));
    assert!(unpacked_md.contains("assets/image-2.svg"));
    assert_eq!(fs::read(w.file("unpacked/assets/image-1.svg")).unwrap(), svg_a);
    assert_eq!(fs::read(w.file("unpacked/assets/image-2.svg")).unwrap(), svg_b);

    // Reserved/unsafe FAT & Windows stem characters (including dotted reserved prefixes) fall back to portable filenames.
    fs::copy(w.file("lesson.smd"), w.file("CON.smd")).unwrap();
    success(w.run(&["unpack", "CON.smd", "fat-safe/nested"]));
    assert!(w.file("fat-safe/nested/Note.md").exists());
    assert_eq!(fs::read(w.file("fat-safe/nested/assets/image-1.svg")).unwrap(), svg_a);

    fs::copy(w.file("lesson.smd"), w.file("CON.chapter.smd")).unwrap();
    success(w.run(&["unpack", "CON.chapter.smd", "fat-safe-dotted"]));
    assert!(w.file("fat-safe-dotted/Note.md").exists());
    assert!(!w.file("fat-safe-dotted/CON.chapter.md").exists());

    #[cfg(not(windows))]
    {
        fs::copy(w.file("lesson.smd"), w.file("lpt1.notes.smd")).unwrap();
        success(w.run(&["unpack", "lpt1.notes.smd", "fat-safe-lpt1"]));
        assert!(w.file("fat-safe-lpt1/Note.md").exists());
        assert!(!w.file("fat-safe-lpt1/lpt1.notes.md").exists());
    }

    // Assets with reserved Windows/FAT device basenames fail preflight before creating any output.
    {
        use base64::Engine;
        let data_url = format!("data:image/svg+xml;base64,{}", base64::engine::general_purpose::STANDARD.encode(svg_a));
        for reserved_asset in ["assets/CON.svg", "assets/aux.diagram.svg", "assets/com1.svg", "assets/lpt1.notes.svg"] {
            let envelope = serde_json::json!({
                "format": "supermd-smd",
                "version": 1,
                "markdown": format!("# Bad asset\n\n![ok](assets/a-first.svg)\n\n![bad]({reserved_asset})\n"),
                "assets": {
                    "assets/a-first.svg": data_url,
                    reserved_asset: data_url,
                }
            });
            fs::write(w.file("reserved-asset.smd"), envelope.to_string()).unwrap();
            assert!(!w.run(&["unpack", "reserved-asset.smd", "reserved-asset-out/nested"]).status.success());
            assert!(!w.file("reserved-asset-out").exists());

            let existing_out = w.file("reserved-asset-existing");
            let _ = fs::remove_dir_all(&existing_out);
            fs::create_dir(&existing_out).unwrap();
            assert!(!w.run(&["unpack", "reserved-asset.smd", "reserved-asset-existing"]).status.success());
            assert!(fs::read_dir(&existing_out).unwrap().next().is_none());
        }
    }

    // Repeating unpack into the same directory fails without modifying existing files.
    fs::write(w.file("unpacked/lesson.md"), "user edited markdown").unwrap();
    assert!(!w.run(&["unpack", "lesson.smd", "unpacked"]).status.success());
    assert_eq!(fs::read_to_string(w.file("unpacked/lesson.md")).unwrap(), "user edited markdown");

    // Pre-existing Markdown file aborts before creating assets/ or writing any image.
    fs::create_dir(w.file("collide-md")).unwrap();
    fs::write(w.file("collide-md/lesson.md"), "keep existing md").unwrap();
    assert!(!w.run(&["unpack", "lesson.smd", "collide-md"]).status.success());
    assert_eq!(fs::read_to_string(w.file("collide-md/lesson.md")).unwrap(), "keep existing md");
    assert!(!w.file("collide-md/assets").exists());

    // Pre-existing second asset aborts before writing image-1.svg or lesson.md.
    fs::create_dir_all(w.file("collide-asset/assets")).unwrap();
    fs::write(w.file("collide-asset/assets/image-2.svg"), b"keep existing asset").unwrap();
    assert!(!w.run(&["unpack", "lesson.smd", "collide-asset"]).status.success());
    assert_eq!(fs::read(w.file("collide-asset/assets/image-2.svg")).unwrap(), b"keep existing asset");
    assert!(!w.file("collide-asset/assets/image-1.svg").exists());
    assert!(!w.file("collide-asset/lesson.md").exists());

    // Plain Markdown notes are rejected without creating the destination folder.
    assert!(!w.run(&["unpack", "lesson.md", "plain-out"]).status.success());
    assert!(!w.file("plain-out").exists());

    #[cfg(unix)]
    {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let outside = w.file("outside");
        fs::create_dir(&outside).unwrap();

        let link_root = w.file("symlink-out");
        symlink(&outside, &link_root).unwrap();
        assert!(!w.run(&["unpack", "lesson.smd", "symlink-out"]).status.success());
        assert!(!w.run(&["unpack", "lesson.smd", "symlink-out/"]).status.success());
        assert!(!w.run(&["unpack", "lesson.smd", "symlink-out/nested"]).status.success());
        assert!(fs::read_dir(&outside).unwrap().next().is_none());

        // Existing subdirectories inside a symlinked ancestor (relative and absolute) are also rejected.
        let existing_inside = outside.join("existing-sub");
        fs::create_dir(&existing_inside).unwrap();
        assert!(!w.run(&["unpack", "lesson.smd", "symlink-out/existing-sub"]).status.success());
        assert!(!w.run(&["unpack", "lesson.smd", "symlink-out/existing-sub/nested"]).status.success());
        assert!(!w.run(&["unpack", "lesson.smd", link_root.join("existing-sub").to_str().unwrap()]).status.success());
        assert!(!w.run(&["unpack", "lesson.smd", link_root.join("existing-sub/nested").to_str().unwrap()]).status.success());

        let real_parent = w.file("real-parent");
        fs::create_dir(&real_parent).unwrap();
        symlink(&outside, real_parent.join("symlink-mid")).unwrap();
        assert!(!w.run(&["unpack", "lesson.smd", "real-parent/symlink-mid/existing-sub"]).status.success());
        assert!(!w.run(&["unpack", "lesson.smd", "real-parent/symlink-mid/existing-sub/nested"]).status.success());
        assert!(fs::read_dir(&existing_inside).unwrap().next().is_none());
        fs::remove_dir(&existing_inside).unwrap();

        let nested = w.file("with-symlink-assets");
        fs::create_dir(&nested).unwrap();
        symlink(&outside, nested.join("assets")).unwrap();
        assert!(!w.run(&["unpack", "lesson.smd", "with-symlink-assets"]).status.success());
        assert!(!nested.join("lesson.md").exists());
        assert!(fs::read_dir(&outside).unwrap().next().is_none());

        let dangling = w.file("dangling-link");
        symlink(w.file("missing-target"), &dangling).unwrap();
        assert!(!w.run(&["unpack", "lesson.smd", "dangling-link"]).status.success());
        assert!(!w.run(&["unpack", "lesson.smd", "dangling-link/nested"]).status.success());
        assert!(!w.file("missing-target").exists());

        // Mid-unpack write failure (after assets/* are created, when lesson.md fails to open)
        // rolls back every newly written asset while leaving existing unrelated files intact.
        let midrun = w.file("rollback-midrun");
        fs::create_dir_all(midrun.join("assets")).unwrap();
        fs::write(midrun.join("assets/unrelated.txt"), b"keep me").unwrap();
        let mut readonly = fs::metadata(&midrun).unwrap().permissions();
        readonly.set_mode(0o555);
        fs::set_permissions(&midrun, readonly).unwrap();
        let probe_blocked = fs::File::create(midrun.join("probe")).is_err();
        if probe_blocked {
            assert!(!w.run(&["unpack", "lesson.smd", "rollback-midrun"]).status.success());
            assert!(!midrun.join("assets/image-1.svg").exists());
            assert!(!midrun.join("assets/image-2.svg").exists());
            assert!(!midrun.join("lesson.md").exists());
            assert_eq!(fs::read(midrun.join("assets/unrelated.txt")).unwrap(), b"keep me");
        }
        let mut restore = fs::metadata(&midrun).unwrap().permissions();
        restore.set_mode(0o755);
        fs::set_permissions(&midrun, restore).unwrap();
    }
}

fn inflate_pdf_streams(bytes: &[u8]) -> String {
    use std::io::Read;
    let mut text = String::from_utf8_lossy(bytes).into_owned();
    let mut pos = 0usize;
    while let Some(rel) = bytes[pos..].windows(6).position(|w| w == b"stream") {
        let mut s = pos + rel + 6;
        if bytes.get(s) == Some(&b'\r') && bytes.get(s + 1) == Some(&b'\n') {
            s += 2;
        } else if bytes.get(s) == Some(&b'\n') {
            s += 1;
        } else {
            pos = s;
            continue;
        }
        let Some(end_rel) = bytes[s..].windows(9).position(|w| w == b"endstream") else {
            break;
        };
        let raw = &bytes[s..s + end_rel];
        let trimmed = raw.strip_suffix(b"\r\n").or_else(|| raw.strip_suffix(b"\n")).unwrap_or(raw);
        let mut out = Vec::new();
        if flate2::read::ZlibDecoder::new(trimmed).read_to_end(&mut out).is_ok() {
            text.push('\n');
            text.push_str(&String::from_utf8_lossy(&out));
        }
        pos = s + end_rel + 9;
    }
    text
}

#[test]
fn cli_and_in_app_prepared_pdf_exports_produce_identical_pdf_properties_and_omit_frontmatter() {
    let w = Workspace::new();
    let raw_note = "\u{feff}---  \ntitle: \"Analytical Mechanics\"\nauthor: \"Joseph-Louis Lagrange\"\ndescription: \"Variational principles and Euler-Lagrange equations\"\nkeywords: [mechanics, calculus-of-variations]\ndate: 2026-05-20\n...\n\n# Action Principle\n\n$$\\delta S = 0$$\n";
    fs::write(w.file("mechanics.md"), raw_note).unwrap();
    success(w.run(&["export", "mechanics.md", "cli.pdf"]));
    pdf(&w.file("cli.pdf"));

    // Simulate in-app preparePdf output sent over export-json.
    let prepared_note = "\u{feff}---  \ntitle: \"Analytical Mechanics\"\nauthor: \"Joseph-Louis Lagrange\"\ndescription: \"Variational principles and Euler-Lagrange equations\"\nkeywords: [mechanics, calculus-of-variations]\ndate: 2026-05-20\n...\n\n# Action Principle\n\n$$\n\\delta S = 0\n$$\n";
    let request = serde_json::json!({
        "content": prepared_note,
        "assets": {},
        "options": {}
    });
    let mut child = Command::new(env!("CARGO_BIN_EXE_smd-engine"))
        .current_dir(&w.0)
        .args(["export-json", "app.pdf"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(request.to_string().as_bytes()).unwrap();
    success(child.wait_with_output().unwrap());
    pdf(&w.file("app.pdf"));

    let cli_bytes = fs::read(w.file("cli.pdf")).unwrap();
    let app_bytes = fs::read(w.file("app.pdf")).unwrap();
    let cli_corpus = inflate_pdf_streams(&cli_bytes);
    let app_corpus = inflate_pdf_streams(&app_bytes);

    for expected in [
        "Analytical Mechanics",
        "Joseph-Louis Lagrange",
        "Variational principles and Euler-Lagrange equations",
        "calculus-of-variations",
    ] {
        assert!(cli_corpus.contains(expected), "CLI PDF missing {expected}");
        assert!(app_corpus.contains(expected), "App PDF missing {expected}");
    }
    assert!(cli_corpus.contains("2026-05-20") || cli_corpus.contains("D:20260520"));
    assert!(app_corpus.contains("2026-05-20") || app_corpus.contains("D:20260520"));
    assert_eq!(cli_bytes, app_bytes, "CLI and in-app PDF exports with deterministic date must have identical metadata and bytes");
}

#[test]
fn cli_distinguishes_outside_root_from_missing_and_preserves_output_on_oversized_assets() {
    use base64::Engine;

    let w = Workspace::new();
    fs::create_dir_all(w.file("notes")).unwrap();

    let valid_svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32"><rect width="32" height="32" fill="#386a57"/></svg>"##;
    let outside_svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32"><circle cx="16" cy="16" r="12" fill="#b3261e"/></svg>"##;
    fs::write(w.file("notes/diagram.svg"), valid_svg).unwrap();
    fs::write(w.file("outside-root.svg"), outside_svg).unwrap();

    // 1. Normal portable pack and PDF export checks with explicit exit code 0 assertions.
    fs::write(
        w.file("notes/normal.md"),
        "# Authorized Note\n\n![Diagram](diagram.svg)\n\n$$e^{i\\pi} + 1 = 0$$\n",
    )
    .unwrap();

    let pack_ok = w.run(&["pack", "notes/normal.md", "notes/normal.smd"]);
    assert_eq!(
        pack_ok.status.code(),
        Some(0),
        "normal pack should exit 0, stderr: {}",
        String::from_utf8_lossy(&pack_ok.stderr)
    );
    let packed_bytes = fs::read(w.file("notes/normal.smd")).unwrap();
    assert!(packed_bytes.starts_with(&[0x1f, 0x8b]), "packed .smd must use gzip envelope");
    let inspect_ok = w.run(&["inspect", "notes/normal.smd"]);
    assert_eq!(inspect_ok.status.code(), Some(0));
    let inspected: serde_json::Value = serde_json::from_slice(&inspect_ok.stdout).unwrap();
    assert_eq!(inspected["format"], "supermd-smd");
    assert_eq!(inspected["assets"][0]["bytes"], valid_svg.len());

    let export_md_ok = w.run(&["export", "notes/normal.md", "notes/normal.pdf"]);
    assert_eq!(
        export_md_ok.status.code(),
        Some(0),
        "normal markdown export should exit 0, stderr: {}",
        String::from_utf8_lossy(&export_md_ok.stderr)
    );
    pdf(&w.file("notes/normal.pdf"));

    let export_smd_ok = w.run(&["export", "notes/normal.smd", "notes/normal-from-smd.pdf"]);
    assert_eq!(
        export_smd_ok.status.code(),
        Some(0),
        "normal portable export should exit 0, stderr: {}",
        String::from_utf8_lossy(&export_smd_ok.stderr)
    );
    pdf(&w.file("notes/normal-from-smd.pdf"));

    // Sentinel preexisting outputs that every refused CLI command must leave untouched.
    let preexisting_pdf = b"%PDF-1.4\n% preexisting user export sentinel\n";
    let preexisting_smd = b"preexisting portable archive sentinel bytes";
    fs::write(w.file("preserved.pdf"), preexisting_pdf).unwrap();
    fs::write(w.file("preserved.smd"), preexisting_smd).unwrap();

    // 2. Real existing file outside the authorized note root vs missing files.
    fs::write(w.file("notes/outside-real.md"), "# Escape\n\n![Outside](../outside-root.svg)\n").unwrap();
    fs::write(w.file("notes/missing-in-root.md"), "# Missing\n\n![Missing](missing-local.svg)\n").unwrap();
    fs::write(w.file("notes/missing-parent.md"), "# Missing Parent\n\n![Missing](../missing-outside.svg)\n").unwrap();

    for (subcommand, destination, sentinel) in [
        ("export", "preserved.pdf", preexisting_pdf.as_slice()),
        ("pack", "preserved.smd", preexisting_smd.as_slice()),
    ] {
        let outside_out = w.run(&[subcommand, "notes/outside-real.md", destination]);
        let outside_err = String::from_utf8_lossy(&outside_out.stderr);
        assert_eq!(outside_out.status.code(), Some(1), "{subcommand} outside-root must exit 1");
        assert!(
            outside_err.contains("Image is outside the note folder"),
            "{subcommand} on a real file outside the authorized root must report boundary refusal, got: {outside_err}"
        );
        assert_eq!(fs::read(w.file(destination)).unwrap(), sentinel);

        for missing_note in ["notes/missing-in-root.md", "notes/missing-parent.md"] {
            let missing_out = w.run(&[subcommand, missing_note, destination]);
            let missing_err = String::from_utf8_lossy(&missing_out.stderr);
            assert_eq!(missing_out.status.code(), Some(1), "{subcommand} {missing_note} must exit 1");
            assert!(!missing_err.trim().is_empty(), "{subcommand} {missing_note} must report an error");
            assert!(
                !missing_err.contains("Image is outside the note folder"),
                "{subcommand} {missing_note} must report a missing file rather than an outside-root refusal, got: {missing_err}"
            );
            assert_ne!(outside_err.as_ref(), missing_err.as_ref());
            assert_eq!(fs::read(w.file(destination)).unwrap(), sentinel);
        }
    }

    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(w.file("outside-root.svg"), w.file("notes/symlink-outside.svg")).unwrap();
        fs::write(w.file("notes/outside-symlink.md"), "# Symlink Escape\n\n![Symlink](symlink-outside.svg)\n").unwrap();
        for (subcommand, destination, sentinel) in [
            ("export", "preserved.pdf", preexisting_pdf.as_slice()),
            ("pack", "preserved.smd", preexisting_smd.as_slice()),
        ] {
            let sym_out = w.run(&[subcommand, "notes/outside-symlink.md", destination]);
            let sym_err = String::from_utf8_lossy(&sym_out.stderr);
            assert_eq!(sym_out.status.code(), Some(1));
            assert!(
                sym_err.contains("Image is outside the note folder"),
                "{subcommand} symlink to real outside file must report boundary refusal, got: {sym_err}"
            );
            assert_eq!(fs::read(w.file(destination)).unwrap(), sentinel);
        }
    }

    // 3. Synthetic oversized asset (> 25 MB) must be refused with exit code 1 and preserve preexisting outputs.
    let svg_prefix = br#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><!--"#;
    let svg_suffix = br#"--><rect width="16" height="16" fill="black"/></svg>"#;
    let target_len = smd_core::portable::MAX_IMAGE + 1;
    let mut oversized_svg = Vec::with_capacity(target_len);
    oversized_svg.extend_from_slice(svg_prefix);
    oversized_svg.resize(target_len - svg_suffix.len(), b'a');
    oversized_svg.extend_from_slice(svg_suffix);
    assert_eq!(oversized_svg.len(), smd_core::portable::MAX_IMAGE + 1);
    fs::write(w.file("notes/oversized.svg"), &oversized_svg).unwrap();
    fs::write(w.file("notes/oversized.md"), "# Oversized\n\n![Huge](oversized.svg)\n").unwrap();

    for (subcommand, destination, sentinel) in [
        ("export", "preserved.pdf", preexisting_pdf.as_slice()),
        ("pack", "preserved.smd", preexisting_smd.as_slice()),
    ] {
        let huge_out = w.run(&[subcommand, "notes/oversized.md", destination]);
        let huge_err = String::from_utf8_lossy(&huge_out.stderr);
        assert_eq!(huge_out.status.code(), Some(1), "{subcommand} oversized asset must exit 1");
        assert!(
            huge_err.contains("Image exceeds 25 MB"),
            "{subcommand} oversized asset must report size refusal, got: {huge_err}"
        );
        assert_eq!(
            fs::read(w.file(destination)).unwrap(),
            sentinel,
            "{subcommand} must preserve preexisting {destination} when refusing an oversized asset"
        );
    }

    let inline_oversized_b64 = base64::engine::general_purpose::STANDARD.encode(&oversized_svg);
    fs::write(
        w.file("notes/oversized-inline.md"),
        format!("# Inline Oversized\n\n![Huge](data:image/svg+xml;base64,{inline_oversized_b64})\n"),
    )
    .unwrap();
    for (subcommand, destination, sentinel) in [
        ("export", "preserved.pdf", preexisting_pdf.as_slice()),
        ("pack", "preserved.smd", preexisting_smd.as_slice()),
    ] {
        let inline_out = w.run(&[subcommand, "notes/oversized-inline.md", destination]);
        let inline_err = String::from_utf8_lossy(&inline_out.stderr);
        assert_eq!(inline_out.status.code(), Some(1), "{subcommand} oversized inline asset must exit 1");
        assert!(
            inline_err.contains("Image exceeds 25 MB"),
            "{subcommand} oversized inline asset must report size refusal, got: {inline_err}"
        );
        assert_eq!(
            fs::read(w.file(destination)).unwrap(),
            sentinel,
            "{subcommand} must preserve preexisting {destination} when refusing an oversized inline asset"
        );
    }
}

#[test]
fn pack_and_export_share_local_asset_resolution_preserving_reference_keys_and_limits() {
    use base64::Engine;

    let w = Workspace::new();
    fs::create_dir_all(w.file("notes/DM Images")).unwrap();
    fs::create_dir_all(w.file("notes/figures")).unwrap();

    let svg_primary = br##"<svg xmlns="http://www.w3.org/2000/svg" width="32" height="24"><rect width="32" height="24" fill="#2463b3"/></svg>"##;
    let svg_encoded_name = br##"<svg xmlns="http://www.w3.org/2000/svg" width="28" height="28"><circle cx="14" cy="14" r="10" fill="#386a57"/></svg>"##;
    let plot_png = base64::engine::general_purpose::STANDARD
        .decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==")
        .unwrap();
    let outside_svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24"><rect width="24" height="24" fill="#b3261e"/></svg>"##;

    fs::write(w.file("notes/diagram.svg"), svg_primary).unwrap();
    fs::write(w.file("notes/DM Images/fig#1.svg"), svg_encoded_name).unwrap();
    fs::write(w.file("notes/figures/plot.png"), &plot_png).unwrap();
    fs::write(w.file("outside-root.svg"), outside_svg).unwrap();

    let suffixed_note = [
        "# Shared Local Asset Resolution",
        "",
        "![Query only](diagram.svg?v=1)",
        "",
        "![Fragment only](diagram.svg#dark)",
        "",
        "![Query and fragment](diagram.svg?v=1#dark)",
        "",
        "![Repeated identical reference key](diagram.svg?v=1#dark)",
        "",
        "![Fragment before query](diagram.svg#light?v=2)",
        "",
        "![Encoded space and hash with suffixes](DM%20Images/fig%231.svg?rev=3#panel)",
        "",
        "![Nested raster with suffixes](figures/plot.png?dpi=300#fig-2)",
        "",
    ]
    .join("\n");
    fs::write(w.file("notes/suffixed.md"), &suffixed_note).unwrap();

    // 1. Both export and pack resolve local query/fragment suffixes while preserving original reference keys.
    let export_out = w.run(&["export", "notes/suffixed.md", "notes/suffixed.pdf"]);
    assert_eq!(
        export_out.status.code(),
        Some(0),
        "export with query/fragment suffixes should exit 0, stderr: {}",
        String::from_utf8_lossy(&export_out.stderr)
    );
    pdf(&w.file("notes/suffixed.pdf"));
    let exported_pdf_bytes = fs::read(w.file("notes/suffixed.pdf")).unwrap();
    let exported_pdf_latin1 = String::from_utf8_lossy(&exported_pdf_bytes);
    assert!(
        exported_pdf_latin1.contains("/Subtype /Image") || exported_pdf_latin1.contains("/Subtype/Image"),
        "Raster PNG with query and fragment suffixes must be embedded in exported PDF"
    );

    let pack_out = w.run(&["pack", "notes/suffixed.md", "notes/suffixed.smd"]);
    assert_eq!(
        pack_out.status.code(),
        Some(0),
        "pack with query/fragment suffixes should exit 0, stderr: {}",
        String::from_utf8_lossy(&pack_out.stderr)
    );
    let packed_doc = smd_core::portable::PortableDocument::decode_bytes(&fs::read(w.file("notes/suffixed.smd")).unwrap()).unwrap();
    // 7 image tags, with `diagram.svg?v=1#dark` repeated twice -> 6 distinct original reference keys.
    assert_eq!(
        packed_doc.assets.len(),
        6,
        "pack must deduplicate identical reference keys while preserving distinct query/fragment reference keys"
    );
    assert_eq!(packed_doc.markdown.matches("assets/image-3.svg").count(), 2);
    assert_eq!(smd_core::portable::image_bytes(&packed_doc.assets["assets/image-1.svg"]).unwrap().1, svg_primary);
    assert_eq!(smd_core::portable::image_bytes(&packed_doc.assets["assets/image-5.svg"]).unwrap().1, svg_encoded_name);
    assert_eq!(smd_core::portable::image_bytes(&packed_doc.assets["assets/image-6.png"]).unwrap().1, plot_png);

    let export_packed = w.run(&["export", "notes/suffixed.smd", "notes/suffixed-from-smd.pdf"]);
    assert_eq!(
        export_packed.status.code(),
        Some(0),
        "export of packed .smd should exit 0, stderr: {}",
        String::from_utf8_lossy(&export_packed.stderr)
    );
    pdf(&w.file("notes/suffixed-from-smd.pdf"));

    // 2. Re-packing a portable note preserves embedded asset lookup by exact reference key alongside new suffixed local files.
    let mut mixed_portable = packed_doc;
    mixed_portable.markdown.push_str("\n![Fresh local](diagram.svg?fresh=1#callout)\n");
    fs::create_dir_all(w.file("repack")).unwrap();
    fs::write(w.file("repack/diagram.svg"), svg_primary).unwrap();
    fs::write(w.file("repack/mixed.smd"), mixed_portable.encode_compressed().unwrap()).unwrap();
    let repack_out = w.run(&["pack", "repack/mixed.smd", "repack/repacked.smd"]);
    assert_eq!(
        repack_out.status.code(),
        Some(0),
        "re-packing portable note with embedded and suffixed local assets should exit 0, stderr: {}",
        String::from_utf8_lossy(&repack_out.stderr)
    );
    let repacked_doc = smd_core::portable::PortableDocument::decode_bytes(&fs::read(w.file("repack/repacked.smd")).unwrap()).unwrap();
    assert_eq!(repacked_doc.assets.len(), 7);
    assert_eq!(smd_core::portable::image_bytes(&repacked_doc.assets["assets/image-5.svg"]).unwrap().1, svg_encoded_name);

    // 3. Matching explicit remote-download consent, root containment, and 25 MB size limits across pack and export.
    let preexisting_pdf = b"%PDF-1.4\n% preserved export sentinel\n";
    let preexisting_smd = b"preserved portable sentinel";
    fs::write(w.file("keep.pdf"), preexisting_pdf).unwrap();
    fs::write(w.file("keep.smd"), preexisting_smd).unwrap();

    for (name, remote_url) in [
        ("remote-https.md", "https://example.invalid/diagram.svg?v=1#dark"),
        ("remote-http.md", "http://example.invalid/diagram.svg"),
        ("remote-proto-rel.md", "//example.invalid/diagram.svg?v=1#dark"),
    ] {
        fs::write(w.file(&format!("notes/{name}")), format!("# Remote\n\n![Remote]({remote_url})\n")).unwrap();
        for (subcommand, destination, sentinel) in [
            ("export", "keep.pdf", preexisting_pdf.as_slice()),
            ("pack", "keep.smd", preexisting_smd.as_slice()),
        ] {
            let out = w.run(&[subcommand, &format!("notes/{name}"), destination]);
            let err = String::from_utf8_lossy(&out.stderr);
            assert_eq!(out.status.code(), Some(1), "{subcommand} {name} must exit 1");
            assert!(
                err.contains("Remote image requires explicit download in the app"),
                "{subcommand} {name} must enforce explicit remote-download consent, got: {err}"
            );
            assert_eq!(fs::read(w.file(destination)).unwrap(), sentinel);
        }
    }

    fs::write(
        w.file("notes/outside-suffixed.md"),
        "# Outside\n\n![Escape](../outside-root.svg?v=1#dark)\n",
    )
    .unwrap();
    for (subcommand, destination, sentinel) in [
        ("export", "keep.pdf", preexisting_pdf.as_slice()),
        ("pack", "keep.smd", preexisting_smd.as_slice()),
    ] {
        let out = w.run(&[subcommand, "notes/outside-suffixed.md", destination]);
        let err = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(1), "{subcommand} outside-suffixed must exit 1");
        assert!(
            err.contains("Image is outside the note folder"),
            "{subcommand} outside-suffixed must enforce root check, got: {err}"
        );
        assert_eq!(fs::read(w.file(destination)).unwrap(), sentinel);
    }

    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(w.file("outside-root.svg"), w.file("notes/escape-link.svg")).unwrap();
        fs::write(
            w.file("notes/symlink-suffixed.md"),
            "# Symlink Escape\n\n![Escape](escape-link.svg?cache=9#frag)\n",
        )
        .unwrap();
        for (subcommand, destination, sentinel) in [
            ("export", "keep.pdf", preexisting_pdf.as_slice()),
            ("pack", "keep.smd", preexisting_smd.as_slice()),
        ] {
            let out = w.run(&[subcommand, "notes/symlink-suffixed.md", destination]);
            let err = String::from_utf8_lossy(&out.stderr);
            assert_eq!(out.status.code(), Some(1), "{subcommand} symlink-suffixed must exit 1");
            assert!(
                err.contains("Image is outside the note folder"),
                "{subcommand} symlink-suffixed must enforce root check, got: {err}"
            );
            assert_eq!(fs::read(w.file(destination)).unwrap(), sentinel);
        }
    }

    let svg_prefix = br#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><!--"#;
    let svg_suffix = br#"--><rect width="16" height="16" fill="black"/></svg>"#;
    let target_len = smd_core::portable::MAX_IMAGE + 1;
    let mut oversized_svg = Vec::with_capacity(target_len);
    oversized_svg.extend_from_slice(svg_prefix);
    oversized_svg.resize(target_len - svg_suffix.len(), b'x');
    oversized_svg.extend_from_slice(svg_suffix);
    fs::write(w.file("notes/oversized.svg"), &oversized_svg).unwrap();
    fs::write(
        w.file("notes/oversized-suffixed.md"),
        "# Oversized\n\n![Huge](oversized.svg?cache=1#view)\n",
    )
    .unwrap();
    for (subcommand, destination, sentinel) in [
        ("export", "keep.pdf", preexisting_pdf.as_slice()),
        ("pack", "keep.smd", preexisting_smd.as_slice()),
    ] {
        let out = w.run(&[subcommand, "notes/oversized-suffixed.md", destination]);
        let err = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(1), "{subcommand} oversized-suffixed must exit 1");
        assert!(
            err.contains("Image exceeds 25 MB"),
            "{subcommand} oversized-suffixed must enforce 25 MB limit, got: {err}"
        );
        assert_eq!(fs::read(w.file(destination)).unwrap(), sentinel);
    }

    #[cfg(unix)]
    {
        const CHUNK_LEN: usize = 8_192;
        for (subcommand, destination, sentinel) in [
            ("export", "keep.pdf", preexisting_pdf.as_slice()),
            ("pack", "keep.smd", preexisting_smd.as_slice()),
        ] {
            let fifo_name = format!("growing-{subcommand}.svg");
            let note_rel = format!("notes/growing-{subcommand}.md");
            let fifo_path = w.file(&format!("notes/{fifo_name}"));
            assert!(
                Command::new("mkfifo")
                    .arg(&fifo_path)
                    .status()
                    .unwrap()
                    .success(),
                "mkfifo should create a streaming pipe inside notes/"
            );
            assert_eq!(fs::metadata(&fifo_path).unwrap().len(), 0);
            fs::write(
                w.file(&note_rel),
                format!("# Growing Stream\n\n![Growing]({fifo_name}?stream=1#frag)\n"),
            )
            .unwrap();

            let writer_fifo = fifo_path.clone();
            let opened = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let opened_writer = std::sync::Arc::clone(&opened);
            let writer = std::thread::spawn(move || -> (usize, bool) {
                let mut attempts = 0usize;
                loop {
                    attempts += 1;
                    let Ok(mut out) = fs::OpenOptions::new().write(true).open(&writer_fifo) else {
                        return (0, false);
                    };
                    opened_writer.store(true, Ordering::SeqCst);
                    let chunk = [b'x'; CHUNK_LEN];
                    let target = smd_core::portable::MAX_IMAGE * 2;
                    let mut written = 0usize;
                    let mut stopped_early = false;
                    while written < target {
                        let step = chunk.len().min(target - written);
                        match out.write(&chunk[..step]) {
                            Ok(0) => break,
                            Ok(n) => written += n,
                            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
                            Err(err) => {
                                stopped_early = matches!(
                                    err.kind(),
                                    std::io::ErrorKind::BrokenPipe | std::io::ErrorKind::ConnectionReset
                                );
                                break;
                            }
                        }
                    }
                    if written == 0 && stopped_early && attempts < 2 {
                        continue;
                    }
                    return (written, stopped_early);
                }
            });

            let out = w.run(&[subcommand, &note_rel, destination]);
            if out.status.success() || !opened.load(Ordering::SeqCst) {
                let _ = fs::OpenOptions::new().read(true).write(true).open(&fifo_path);
            }
            let (written, stopped_early) = writer.join().unwrap();
            let err = String::from_utf8_lossy(&out.stderr);
            assert_eq!(out.status.code(), Some(1), "{subcommand} growing-stream must exit 1");
            assert!(
                err.contains("Image exceeds 25 MB"),
                "{subcommand} growing-stream must enforce MAX_IMAGE while reading, got: {err}"
            );
            assert!(
                stopped_early,
                "{subcommand} must close stream early with BrokenPipe instead of draining EOF, writer wrote {written} bytes"
            );
            // On macOS/XNU, dofilewrite returns Err(EPIPE) without reporting partial bytes already copied
            // into the 8 KiB FIFO socket buffer during the final write() call that crosses MAX_IMAGE + 1.
            assert!(
                written + CHUNK_LEN > smd_core::portable::MAX_IMAGE
                    && written <= smd_core::portable::MAX_IMAGE + 4 * 1024 * 1024,
                "{subcommand} must stop reading near MAX_IMAGE + 1 instead of reading 50 MB, writer wrote {written} bytes"
            );
            assert_eq!(fs::read(w.file(destination)).unwrap(), sentinel);
        }
    }
}


