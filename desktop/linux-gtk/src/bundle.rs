use crate::{assets, note::Format};
use crate::i18n::tr;
use base64::{engine::general_purpose::STANDARD, Engine};
use pulldown_cmark::{Event, Tag, TagEnd};
use smd_portable::{asset_mime, image_bytes, PortableDocument};
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::Arc,
};
use tempfile::NamedTempFile;

#[derive(Clone, Copy)]
pub(super) enum Export {
    Portable,
    Markdown,
    Archive,
}

pub(super) fn write(
    output: &Path,
    source: &Path,
    markdown: String,
    original: Format,
    kind: Export,
) -> Result<(), String> {
    if output
        .symlink_metadata()
        .is_ok_and(|meta| meta.is_symlink())
    {
        return Err(tr("Choose a destination that is not a symbolic link.").into());
    }
    let folder = output
        .parent()
        .and_then(|parent| parent.canonicalize().ok())
        .ok_or(tr("The export folder is unavailable."))?;
    let output = folder.join(output.file_name().ok_or(tr("Choose a file for the export."))?);
    if source.canonicalize().is_ok_and(|path| path == output) {
        return Err(tr("Choose a different path to preserve the original note.").into());
    }
    if markdown.len() > 20_000_000 {
        return Err(tr("The export supports up to 20 MB of note text.").into());
    }
    let portable = prepare(markdown, &gtk::gio::File::for_path(source), original, false)?;
    match kind {
        Export::Portable => {
            let document = PortableDocument::new(
                portable.markdown,
                portable
                    .assets
                    .into_iter()
                    .map(|(path, data)| (path, data.to_string()))
                    .collect(),
            );
            let bytes = document
                .encode_compressed()
                .map_err(|error| error.to_string())?;
            publish(&output, |file| file.write_all(&bytes))
        }
        Export::Markdown => write_markdown(&output, portable),
        Export::Archive => {
            // Obsidian-ready: the engine turns step cards, diagrams and charts
            // into plain Markdown and SVG, keeping maths, Mermaid and links.
            let engine = crate::engine_path().ok_or(tr("The native engine is unavailable."))?;
            let name = output.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            let request = serde_json::json!({ "notes": [{
                "name": name,
                "content": portable.markdown,
                "assets": portable.assets.iter().map(|(key, data)| (key.clone(), data.to_string())).collect::<BTreeMap<_, _>>(),
            }] })
            .to_string();
            let mut child = std::process::Command::new(engine)
                .arg("obsidian-json")
                .arg(&output)
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::piped())
                .spawn()
                .map_err(|error| error.to_string())?;
            child.stdin.take().ok_or("No engine input")?.write_all(request.as_bytes()).map_err(|error| error.to_string())?;
            let result = child.wait_with_output().map_err(|error| error.to_string())?;
            if result.status.success() {
                Ok(())
            } else {
                Err(String::from_utf8_lossy(&result.stderr).lines().next().unwrap_or_default().to_string())
            }
        }
    }
}

pub(super) struct Bundle {
    pub(super) markdown: String,
    pub(super) assets: BTreeMap<String, Arc<str>>,
}

/// What the PDF engine needs: the note with every image it shows (in the
/// bundle, beside the note, inline, or on the web, downloaded now) as an
/// asset. Blocks on downloads; run it off the main thread.
pub(super) fn pdf_input(markdown: String, file: &gtk::gio::File, original: Format) -> Result<Bundle, String> {
    prepare(markdown, file, original, true)
}

/// The picture `target` names, if it can be found (and, with `remote`,
/// downloaded): `Ok(None)` for a target that is no picture at all.
fn linked(
    file: &gtk::gio::File,
    original: &Format,
    target: &str,
    remote: bool,
) -> Result<Option<(&'static str, Arc<str>)>, String> {
    if let Some(image) = assets::Image::resolve(file, original, target) {
        return image_data(image)
            .map(Some)
            .ok_or_else(|| trf!("Could not bundle the image {target}.", target = target).to_string());
    }
    let url = if target.starts_with("//") { format!("https:{target}") } else { target.to_owned() };
    if !remote || !(url.starts_with("https://") || url.starts_with("http://")) {
        return Ok(None);
    }
    let failed = || trf!("Could not download the image {target}.", target = target).to_string();
    let bytes = crate::remote::get(&url, smd_portable::MAX_IMAGE).ok_or_else(failed)?;
    let mime = match smd_portable::sniff_image(&bytes) {
        Some(mime) => mime,
        None if is_svg(&bytes) => "image/svg+xml",
        None => return Err(failed()),
    };
    Ok(Some((mime, data_url(mime, &bytes))))
}

fn is_svg(bytes: &[u8]) -> bool {
    let start = String::from_utf8_lossy(&bytes[..bytes.len().min(1024)]).to_ascii_lowercase();
    let start = start.trim_start_matches('\u{feff}').trim_start();
    start.starts_with("<svg") || (start.starts_with("<?xml") || start.starts_with("<!--")) && start.contains("<svg")
}

fn prepare(
    markdown: String,
    file: &gtk::gio::File,
    original: Format,
    remote: bool,
) -> Result<Bundle, String> {
    let mut assets = match &original {
        Format::Portable { .. } => original.assets(),
        Format::Markdown { .. } => BTreeMap::new(),
    };
    let mut bytes: usize = assets.values().map(|data| data.len()).sum();
    let mut ids = 0;
    let mut mapped = HashMap::<String, String>::new();
    let mut replacements = Vec::new();
    // Parse as the reader does, so images it shows are the ones packed.
    let prepared = smd_document::Prepared::new(&markdown);
    let mut events = prepared.events();
    while let Some((event, range)) = events.next() {
        match event {
            Event::Start(Tag::Image {
                dest_url, title, ..
            }) => {
                let target = dest_url.as_ref();
                if assets.contains_key(target) {
                    continue;
                }
                let name = if let Some(name) = mapped.get(target) {
                    name.clone()
                } else {
                    let Some((mime, data)) = linked(file, &original, target, remote)? else {
                        continue;
                    };
                    let name = insert(&mut assets, &mut ids, &mut bytes, mime, data)?;
                    mapped.insert(target.into(), name.clone());
                    name
                };
                let mut alt = String::new();
                for (event, _) in events.by_ref() {
                    match event {
                        Event::End(TagEnd::Image) => break,
                        Event::Text(text) | Event::Code(text) => alt.push_str(
                            &text
                                .replace('\\', "\\\\")
                                .replace('[', "\\[")
                                .replace(']', "\\]"),
                        ),
                        Event::SoftBreak | Event::HardBreak => alt.push(' '),
                        _ => {}
                    }
                }
                let title = if title.is_empty() {
                    String::new()
                } else {
                    format!(" \"{}\"", title.replace('\\', "\\\\").replace('"', "\\\""))
                };
                replacements.push((range, format!("![{alt}]({name}{title})")));
            }
            _ => {}
        }
    }
    drop(events);
    drop(prepared);
    // Images written inside Markdown step decks travel with the note too.
    for image in smd_document::step_images(&markdown) {
        let target = image.target.as_str();
        if assets.contains_key(target) {
            continue;
        }
        let name = if let Some(name) = mapped.get(target) {
            name.clone()
        } else {
            let Some((mime, data)) = linked(file, &original, target, remote)? else {
                continue;
            };
            let name = insert(&mut assets, &mut ids, &mut bytes, mime, data)?;
            mapped.insert(target.into(), name.clone());
            name
        };
        let alt = image.alt.replace('\\', "\\\\").replace('[', "\\[").replace(']', "\\]");
        let title = if image.title.is_empty() {
            String::new()
        } else {
            format!(" \"{}\"", image.title.replace('\\', "\\\\").replace('"', "\\\""))
        };
        replacements.push((image.range, format!("![{alt}]({name}{title})")));
    }
    replacements.sort_by_key(|(range, _)| range.start);
    let mut markdown = markdown;
    for (range, text) in replacements.into_iter().rev() {
        markdown.replace_range(range, &text);
    }
    Ok(Bundle { markdown, assets })
}

fn data_url(mime: &str, bytes: &[u8]) -> Arc<str> {
    format!("data:{mime};base64,{}", STANDARD.encode(bytes)).into()
}

fn image_data(image: assets::Image) -> Option<(&'static str, Arc<str>)> {
    match image {
        assets::Image::Embedded(data) => {
            let (mime, _) = image_bytes(&data).ok()?;
            Some((mime_for(mime)?, data))
        }
        assets::Image::Local(path) => {
            let mime = asset_mime(path.file_name()?.to_str()?)?;
            Some((mime, data_url(mime, &assets::read_image(&path)?)))
        }
        assets::Image::Svg(svg) => {
            Some(("image/svg+xml", data_url("image/svg+xml", svg.as_bytes())))
        }
        assets::Image::YouTube { .. } => None,
    }
}

fn mime_for(mime: &str) -> Option<&'static str> {
    let suffix = mime.strip_prefix("image/")?.split('+').next()?;
    asset_mime(&format!("image.{suffix}"))
}

fn insert(
    assets: &mut BTreeMap<String, Arc<str>>,
    id: &mut usize,
    bytes: &mut usize,
    mime: &str,
    data: Arc<str>,
) -> Result<String, String> {
    if assets.len() == 512 || *bytes + data.len() > 101_000_000 {
        return Err(tr("The export contains too many images or exceeds the image size budget.").into());
    }
    let suffix = mime
        .trim_start_matches("image/")
        .split('+')
        .next()
        .unwrap_or("png");
    loop {
        *id += 1;
        let name = format!("assets/linked-{id}.{suffix}");
        if let std::collections::btree_map::Entry::Vacant(entry) = assets.entry(name.clone()) {
            *bytes += data.len();
            entry.insert(data);
            return Ok(name);
        }
    }
}

fn publish(
    output: &Path,
    write: impl FnOnce(&mut fs::File) -> io::Result<()>,
) -> Result<(), String> {
    let result = (|| -> io::Result<()> {
        let folder = output
            .parent()
            .ok_or_else(|| io::Error::other(tr("No export folder")))?;
        let mut staged = NamedTempFile::new_in(folder)?;
        write(staged.as_file_mut())?;
        staged.as_file().sync_all()?;
        staged.persist(output)?;
        Ok(())
    })();
    result.map_err(|error| error.to_string())
}

fn write_markdown(output: &Path, bundle: Bundle) -> Result<(), String> {
    let mut copied = Vec::new();
    let result = publish(output, |file| {
        let parent = output
            .parent()
            .ok_or_else(|| io::Error::other(tr("No export folder")))?;
        if !bundle.assets.is_empty() {
            let folder = parent.join("assets");
            match fs::create_dir(&folder) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                    if !folder.symlink_metadata()?.is_dir() {
                        return Err(io::Error::other(tr("The assets path must be a folder.")));
                    }
                }
                Err(error) => return Err(error),
            }
            for (name, data) in bundle.assets {
                let (_, bytes) = image_bytes(&data).map_err(io::Error::other)?;
                publish_asset(parent.join(name), &bytes, &mut copied)?;
            }
        }
        file.write_all(bundle.markdown.as_bytes())
    });
    if result.is_err() {
        for path in copied {
            let _ = fs::remove_file(path);
        }
    }
    result
}

fn publish_asset(path: PathBuf, bytes: &[u8], copied: &mut Vec<PathBuf>) -> io::Result<()> {
    let mut staged = NamedTempFile::new_in(path.parent().unwrap())?;
    staged.write_all(bytes)?;
    staged.as_file().sync_all()?;
    match staged.persist_noclobber(&path) {
        Ok(_) => copied.push(path),
        Err(error) if error.error.kind() == io::ErrorKind::AlreadyExists => {
            let metadata = path.symlink_metadata()?;
            if !metadata.is_file()
                || metadata.len() != bytes.len() as u64
                || assets::read_image(&path).as_deref() != Some(bytes)
            {
                return Err(io::Error::other(trf!(
                    "An image with different contents already exists at {path}.",
                    path = path.display()
                )));
            }
        }
        Err(error) => return Err(error.error),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    const SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="32" height="16"><rect width="32" height="16"/></svg>"#;

    #[test]
    fn pdf_input_carries_local_and_inline_pictures_of_plain_markdown() {
        let folder = tempfile::tempdir().unwrap();
        fs::write(folder.path().join("input.svg"), SVG).unwrap();
        let inline = format!("data:image/svg+xml;base64,{}", STANDARD.encode(SVG));
        let text = format!("![a](input.svg) and ![b]({inline}) and ![web](https://example.invalid/x.png)\n");
        let file = gtk::gio::File::for_path(folder.path().join("note.md"));
        let bundle = pdf_input(text, &file, Format::Markdown { utf8_bom: false });
        // The web picture cannot be fetched (no network in tests): named.
        let error = bundle.err().unwrap();
        assert!(error.contains("https://example.invalid/x.png"), "{error}");
        let text = "![a](input.svg) then ![a again](input.svg)\n".to_string();
        let bundle = pdf_input(text, &file, Format::Markdown { utf8_bom: false }).unwrap();
        assert_eq!(bundle.assets.len(), 1);
        let (name, data) = bundle.assets.iter().next().unwrap();
        assert!(data.starts_with("data:image/svg+xml;base64,"));
        assert_eq!(bundle.markdown, format!("![a]({name}) then ![a again]({name})\n"));
    }

    /// Network: web pictures (and protocol-relative ones) are downloaded
    /// and the engine typesets them with a local one into a PDF.
    #[test]
    #[ignore]
    fn pdf_input_downloads_web_pictures_for_the_engine() {
        let folder = tempfile::tempdir().unwrap();
        fs::write(folder.path().join("input.svg"), SVG).unwrap();
        let text = "![a](input.svg)\n\n![png](https://upload.wikimedia.org/wikipedia/commons/4/47/PNG_transparency_demonstration_1.png)\n\n![svg](//upload.wikimedia.org/wikipedia/commons/0/02/SVG_logo.svg)\n".to_string();
        let file = gtk::gio::File::for_path(folder.path().join("note.md"));
        let bundle = pdf_input(text, &file, Format::Markdown { utf8_bom: false }).unwrap();
        assert_eq!(bundle.assets.len(), 3, "{}", bundle.markdown);
        let Some(engine) = std::env::var_os("SUPERMD_ENGINE_PATH") else { return };
        let assets: HashMap<_, _> = bundle.assets.iter().filter_map(|(key, data)| data.split_once(',').map(|(_, b)| (key, b))).collect();
        let input = serde_json::json!({ "content": bundle.markdown, "assets": assets, "options": {} }).to_string();
        let output = folder.path().join("out.pdf");
        let mut child = std::process::Command::new(engine).arg("export-json").arg(&output)
            .stdin(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().unwrap();
        child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
        let result = child.wait_with_output().unwrap();
        assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
        assert!(fs::read(&output).unwrap().starts_with(b"%PDF"));
    }

    #[test]
    fn relocates_images_and_packages_native_diagrams() {
        let source_dir = tempfile::tempdir().unwrap();
        let export_dir = tempfile::tempdir().unwrap();
        let source = source_dir.path().join("original.md");
        let text = format!("# Export\n\n![local](input.svg)\n\n![same][image]\n\n[image]: input.svg\n\n```svg\n{SVG}\n```\n\n```mermaid\nflowchart TD\nA --> B\n```\n\n````smd-steps\n## One\n\n![step](input.svg)\n````\n");
        fs::write(source_dir.path().join("input.svg"), SVG).unwrap();
        fs::write(&source, &text).unwrap();
        let format = Format::Markdown { utf8_bom: false };

        let portable = export_dir.path().join("export.smd");
        write(
            &portable,
            &source,
            text.clone(),
            format.clone(),
            Export::Portable,
        )
        .unwrap();
        let packed = PortableDocument::decode_bytes(&fs::read(portable).unwrap()).unwrap();
        assert!(packed.markdown.contains("![local](assets/linked-1.svg)"));
        assert!(packed.markdown.contains("![same](assets/linked-1.svg)"));
        assert!(packed.markdown.contains("![step](assets/linked-1.svg)"));
        assert_eq!(packed.assets.len(), 1);
        assert_eq!(
            image_bytes(&packed.assets["assets/linked-1.svg"])
                .unwrap()
                .1,
            SVG.as_bytes()
        );

        let markdown = export_dir.path().join("export.md");
        write(
            &markdown,
            &source,
            text.clone(),
            format.clone(),
            Export::Markdown,
        )
        .unwrap();
        assert_eq!(fs::read(&markdown).unwrap(), packed.markdown.as_bytes());
        assert_eq!(
            fs::read(export_dir.path().join("assets/linked-1.svg")).unwrap(),
            SVG.as_bytes()
        );

        // The ZIP is the engine's Obsidian export; run it when one is built.
        if crate::engine_path().is_some() {
            let archive_path = export_dir.path().join("bundle.zip");
            write(&archive_path, &source, text.clone(), format.clone(), Export::Archive).unwrap();
            let mut archive = zip::ZipArchive::new(fs::File::open(archive_path).unwrap()).unwrap();
            let mut markdown = String::new();
            archive.by_name("bundle.md").unwrap().read_to_string(&mut markdown).unwrap();
            assert!(markdown.contains("![local](assets/linked-1.svg)"), "{markdown}");
            assert!(markdown.contains("> [!example]- Step 1 of 1: One\n> ![step](assets/linked-1.svg)"), "{markdown}");
            assert!(markdown.contains("```mermaid\nflowchart TD"), "{markdown}");
            assert!(markdown.contains("![Diagram](assets/bundle-svg-1.svg)"), "{markdown}");
            assert!(archive.by_name("assets/linked-1.svg").is_ok());
        }
        assert_eq!(fs::read_to_string(&source).unwrap(), text);

        let existing_asset = export_dir.path().join("assets/linked-1.svg");
        fs::write(&existing_asset, "different").unwrap();
        let blocked = export_dir.path().join("blocked.md");
        assert!(write(
            &blocked,
            &source,
            text.clone(),
            format.clone(),
            Export::Markdown
        )
        .is_err());
        assert!(!blocked.exists());
        assert_eq!(fs::read_to_string(existing_asset).unwrap(), "different");
        assert!(write(&source, &source, text, format, Export::Markdown).is_err());
    }
}
