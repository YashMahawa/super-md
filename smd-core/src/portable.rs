//! Portable SMD packing and format re-exports for the core CLI.
use anyhow::{bail, Result};
use std::collections::BTreeMap;

pub use smd_portable::*;

/// Offline CLI packing uses parser offsets so code and other Markdown are not
/// reformatted. Reference-style images are replaced at their rendered use site.
pub fn pack(markdown: &str, mut load: impl FnMut(&str) -> Result<String>) -> Result<PortableDocument> {
    use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
    let fm_end = crate::frontmatter::parse_frontmatter(markdown).map(|fm| fm.end).unwrap_or(0);
    let body = &markdown[fm_end..];
    let options = Options::ENABLE_TABLES | Options::ENABLE_FOOTNOTES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS | Options::ENABLE_MATH;
    let mut events = Parser::new_ext(body, options).into_offset_iter();
    let mut assets = BTreeMap::new(); let mut shared = BTreeMap::<String, String>::new(); let mut edits = Vec::new();
    let mut place = |source: String, alt: &str, title: &str, range: std::ops::Range<usize>| -> Result<()> {
        let name = if let Some(name) = shared.get(&source) { name.clone() } else {
            let data = if source.starts_with("data:") { source.clone() } else { load(&source)? };
            let (mime, _) = image_bytes(&data)?; let extension = match mime { "image/svg+xml" => "svg", "image/jpeg" => "jpg", _ => mime.trim_start_matches("image/") };
            let name = format!("assets/image-{}.{}", assets.len() + 1, extension);
            if !new_asset_name(&name) { bail!("Unsafe FMD asset name: {name}"); }
            assets.insert(name.clone(), data); shared.insert(source, name.clone()); name
        };
        let label = alt.replace('\\', "\\\\").replace('[', "\\[").replace(']', "\\]");
        let title = if title.is_empty() { String::new() } else { format!(" \"{}\"", title.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', " ")) };
        edits.push(((range.start + fm_end)..(range.end + fm_end), format!("![{label}](<{name}>{title})")));
        Ok(())
    };
    while let Some((event, range)) = events.next() {
        if let Event::Start(Tag::Image { dest_url, title, .. }) = event {
            let source = dest_url.to_string(); let mut alt = String::new();
            for (event, _) in events.by_ref() { match event { Event::End(TagEnd::Image) => break, Event::Text(text) | Event::Code(text) => alt.push_str(&text), Event::SoftBreak | Event::HardBreak => alt.push(' '), _ => {} } }
            place(source, &alt, &title, range)?;
        }
    }
    // Images written inside Markdown step decks travel with the note too.
    for image in smd_document::step_images(body) {
        place(image.target, &image.alt, &image.title, image.range)?;
    }
    drop(place);
    edits.sort_by_key(|(range, _): &(std::ops::Range<usize>, String)| range.start);
    let mut content = markdown.to_string();
    for (range, image) in edits.into_iter().rev() { content.replace_range(range, &image); }
    let bundle = PortableDocument::new(content, assets); bundle.validate()?; Ok(bundle)
}
#[cfg(test)] mod tests {
    use super::*;
    use base64::{engine::general_purpose::STANDARD, Engine};
    #[test] fn packs_images_written_inside_markdown_step_decks() {
        let svg = format!("data:image/svg+xml;base64,{}", STANDARD.encode(b"<svg xmlns='http://www.w3.org/2000/svg'/>"));
        let doc = pack("![a](a.svg)\n\n````smd-steps\n## One\n\n![b](b.svg)\n````\n", |_| Ok(svg.clone())).unwrap();
        assert_eq!(doc.markdown, "![a](<assets/image-1.svg>)\n\n````smd-steps\n## One\n\n![b](<assets/image-2.svg>)\n````\n");
        assert_eq!(doc.assets.len(), 2);
    }
    #[test] fn round_trips_markdown_without_putting_bytes_in_the_editor() {
        let doc = PortableDocument::new("![Proof](assets/proof.svg)\n\n```mermaid\nA --> B\n```".into(), BTreeMap::from([("assets/proof.svg".into(), format!("data:image/svg+xml;base64,{}", STANDARD.encode(b"<svg xmlns='http://www.w3.org/2000/svg'/>")))]));
        let reopened = PortableDocument::decode(&doc.encode().unwrap()).unwrap();
        assert_eq!(reopened.markdown, doc.markdown); assert_eq!(reopened.assets, doc.assets); assert!(!reopened.markdown.contains("base64"));
    }
    #[test] fn rejects_traversal_active_payloads_and_unknown_versions() {
        for name in ["../x", "assets/../x", "assets/x/y", "/x", "assets/.", "assets/.."] {
            assert!(!asset_name(name));
            assert!(!new_asset_name(name));
        }
        let svg_bytes = b"<svg xmlns='http://www.w3.org/2000/svg' width='24' height='24'><rect width='24' height='24' fill='#386a57'/></svg>";
        let svg_data = format!("data:image/svg+xml;base64,{}", STANDARD.encode(svg_bytes));
        let max_new_key = format!("assets/{}.svg", "a".repeat(146));
        let compat_mid_key = format!("assets/{}.svg", "a".repeat(147));
        let compat_max_key = format!("assets/{}.svg", "a".repeat(155));
        let over_compat_key = format!("assets/{}.svg", "a".repeat(156));
        assert!(new_asset_name(&max_new_key));
        assert!(asset_name(&max_new_key));
        for compat_key in [&compat_mid_key, &compat_max_key] {
            assert!(!new_asset_name(compat_key));
            assert!(asset_name(compat_key));
            let initial_md = format!("# Legacy bundle\n\n![Diagram](<{compat_key}>)\n");
            let legacy = PortableDocument::new(initial_md.clone(), BTreeMap::from([(compat_key.clone(), svg_data.clone())]));
            let mut reopened = PortableDocument::decode_bytes(&legacy.encode_compressed().unwrap()).unwrap();
            assert_eq!(reopened.markdown, initial_md);
            assert_eq!(image_bytes(&reopened.assets[compat_key]).unwrap().1, svg_bytes);
            let pdf_assets = std::collections::HashMap::from([(compat_key.clone(), image_bytes(&reopened.assets[compat_key]).unwrap().1)]);
            let pdf = crate::export(&reopened.markdown, &crate::PdfOptions::default(), &pdf_assets).unwrap();
            assert!(pdf.starts_with(b"%PDF-"));
            reopened.markdown.push_str("\nUpdated note paragraph.\n");
            let resaved = PortableDocument::decode_bytes(&reopened.encode_compressed().unwrap()).unwrap();
            assert!(resaved.markdown.contains(compat_key));
            assert_eq!(image_bytes(&resaved.assets[compat_key]).unwrap().1, svg_bytes);
        }
        for invalid in [over_compat_key.as_str(), "assets/.", "assets/.."] {
            assert!(!new_asset_name(invalid));
            assert!(!asset_name(invalid));
            assert!(PortableDocument::new("notes".into(), BTreeMap::from([(invalid.to_string(), svg_data.clone())])).validate().is_err());
        }
        assert!(image_bytes("data:text/html;base64,eA==").is_err());
        let mut doc = PortableDocument::new("notes".into(), BTreeMap::new()); doc.version = 2; assert!(doc.encode().is_err());
    }
    #[test] fn compressed_v1_round_trip_is_deterministic_and_preserves_assets() {
        let svg = "<svg xmlns='http://www.w3.org/2000/svg'><text>α</text></svg>".as_bytes();
        let doc = PortableDocument::new("# α\n\n![Proof](assets/proof.svg)\n".into(), BTreeMap::from([("assets/proof.svg".into(), format!("data:image/svg+xml;base64,{}", STANDARD.encode(svg)))]));
        let first = doc.encode_compressed().unwrap();
        assert_eq!(first, doc.encode_compressed().unwrap());
        assert_eq!(&first[..2], &[0x1f, 0x8b]);
        let reopened = PortableDocument::decode_bytes(&first).unwrap();
        assert_eq!(reopened.markdown, doc.markdown);
        assert_eq!(image_bytes(&reopened.assets["assets/proof.svg"]).unwrap().1, svg);
        assert_eq!(PortableDocument::decode(&doc.encode().unwrap()).unwrap().markdown, doc.markdown);
    }
    #[test] fn rejects_truncated_and_concatenated_gzip_members() {
        let doc = PortableDocument::new("source".into(), BTreeMap::new());
        let encoded = doc.encode_compressed().unwrap();
        assert!(PortableDocument::decode_bytes(&encoded[..encoded.len()-2]).is_err());
        let mut joined = encoded.clone(); joined.extend_from_slice(&encoded);
        assert!(PortableDocument::decode_bytes(&joined).is_err());
        let mut trailing = encoded.clone(); trailing.push(0);
        assert!(PortableDocument::decode_bytes(&trailing).is_err());
    }
    #[test] fn decodes_and_round_trips_existing_159_char_basename_and_caps_new_names_at_150() {
        let svg_bytes = b"<svg xmlns='http://www.w3.org/2000/svg' width='16' height='16'><circle cx='8' cy='8' r='6' fill='#386a57'/></svg>";
        let svg_data = format!("data:image/svg+xml;base64,{}", STANDARD.encode(svg_bytes));
        let basename_159 = format!("{}.svg", "b".repeat(155));
        assert_eq!(basename_159.len(), 159);
        let key_159 = format!("assets/{basename_159}");
        let markdown = format!("# Existing Envelope\n\n![Figure](<{key_159}>)\n");
        let raw_envelope = serde_json::json!({
            "format": "supermd-smd",
            "version": 1,
            "markdown": markdown,
            "assets": { &key_159: svg_data },
        })
        .to_string();

        let decoded = PortableDocument::decode(&raw_envelope).unwrap();
        assert_eq!(decoded.markdown, markdown);
        assert_eq!(image_bytes(&decoded.assets[&key_159]).unwrap().1, svg_bytes);

        let reencoded_json = decoded.encode().unwrap();
        let reopened_json = PortableDocument::decode(&reencoded_json).unwrap();
        assert_eq!(reopened_json.markdown, markdown);
        assert_eq!(reopened_json.assets, decoded.assets);

        let reencoded_gzip = decoded.encode_compressed().unwrap();
        let reopened_gzip = PortableDocument::decode_bytes(&reencoded_gzip).unwrap();
        assert_eq!(reopened_gzip.markdown, markdown);
        assert_eq!(image_bytes(&reopened_gzip.assets[&key_159]).unwrap().1, svg_bytes);

        let max_new_150 = format!("assets/{}.svg", "b".repeat(146));
        let over_new_151 = format!("assets/{}.svg", "b".repeat(147));
        assert_eq!(max_new_150.strip_prefix("assets/").unwrap().len(), 150);
        assert_eq!(over_new_151.strip_prefix("assets/").unwrap().len(), 151);
        assert!(new_asset_name(&max_new_150));
        assert!(!new_asset_name(&over_new_151));
        assert!(!new_asset_name(&key_159));
    }
}
