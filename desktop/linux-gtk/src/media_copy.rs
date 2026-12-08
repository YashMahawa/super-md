//! One-click copy for what a note shows: pictures (an SVG as SVG or as a
//! themed PNG, a photo or GIF as an image) and tables (as Markdown or as an
//! image). Offered from a hover button and from the right-click menu, with
//! proper clipboard types: `image/svg+xml`, `image/png`, `image/gif`,
//! `text/plain` and `text/html`.

use crate::assets::{Image, Look};
use crate::i18n::tr;
use gtk::{gdk, gio, glib, graphene, prelude::*};
use smd_document::{Run, RunKind, BOLD, ITALIC, STRIKE};
use std::cell::RefCell;
use std::rc::Rc;

/// A picture under the pointer in a note view.
#[derive(Clone)]
pub(super) struct Media {
    pub source: Image,
    pub look: Look,
    /// Where it is drawn, in the view's buffer coordinates.
    pub area: gdk::Rectangle,
}

/// What finds the picture at a point of a view (widget coordinates).
pub(super) type Probe = Rc<dyn Fn(&gtk::TextView, f64, f64) -> Option<Media>>;

/// The copy choices for a picture: (label, action name).
pub(super) fn choices(media: &Media) -> Vec<(&'static str, &'static str)> {
    if media.source.is_vector() && media.source.svg_source().is_some() {
        vec![(tr("Copy as SVG"), "copy-svg"), (tr("Copy as PNG"), "copy-png")]
    } else if media.source.raw_bytes().is_some() {
        vec![(tr("Copy image"), "copy-image")]
    } else {
        Vec::new()
    }
}

/// Run one of `choices` and confirm with a brief "Copied".
pub(super) fn run(widget: &gtk::Widget, media: &Media, action: &str) {
    let copied = match action {
        "copy-svg" => copy_svg(widget, media),
        "copy-png" => copy_png(widget, media),
        "copy-image" => copy_image(widget, media),
        _ => false,
    };
    confirm(widget, copied);
}

fn confirm(widget: &gtk::Widget, copied: bool) {
    let message = if copied { tr("Copied") } else { tr("Could not copy this.") };
    let _ = widget.activate_action("note.copied", Some(&message.to_variant()));
}

fn copy_svg(widget: &gtk::Widget, media: &Media) -> bool {
    let Some(svg) = media.source.svg_source() else { return false };
    let bytes = glib::Bytes::from_owned(svg.clone().into_bytes());
    let provider = gdk::ContentProvider::new_union(&[
        gdk::ContentProvider::for_bytes("image/svg+xml", &bytes),
        gdk::ContentProvider::for_value(&svg.to_value()),
    ]);
    widget.clipboard().set_content(Some(&provider)).is_ok()
}

/// The picture as the reader shows it (theme adaptation included), at
/// twice its on-screen size, on the page colour.
fn copy_png(widget: &gtk::Widget, media: &Media) -> bool {
    let (width, height) = (f64::from(media.area.width().max(1)) * 2.0, f64::from(media.area.height().max(1)) * 2.0);
    let Some(texture) = media.source.themed(width, height, 96 << 20, media.look) else { return false };
    widget.clipboard().set_texture(&on_paper(&texture, media.look.paper));
    true
}

/// A photo or GIF with its own pixels; a GIF keeps its frames (`image/gif`)
/// with a PNG of its first frame for apps that take only stills.
fn copy_image(widget: &gtk::Widget, media: &Media) -> bool {
    let Some((mime, bytes)) = media.source.raw_bytes() else { return false };
    let bytes = glib::Bytes::from_owned(bytes);
    let Ok(texture) = gdk::Texture::from_bytes(&bytes) else { return false };
    if mime == "image/gif" {
        let provider = gdk::ContentProvider::new_union(&[
            gdk::ContentProvider::for_bytes("image/gif", &bytes),
            gdk::ContentProvider::for_value(&texture.to_value()),
        ]);
        return widget.clipboard().set_content(Some(&provider)).is_ok();
    }
    widget.clipboard().set_texture(&texture);
    true
}

/// `texture` over an opaque `paper`, so a picture themed for a dark page
/// stays visible when pasted onto white.
fn on_paper(texture: &gdk::Texture, paper: [u8; 3]) -> gdk::Texture {
    let mut downloader = gdk::TextureDownloader::new(texture);
    downloader.set_format(gdk::MemoryFormat::R8g8b8a8);
    let (bytes, stride) = downloader.download_bytes();
    let (width, height) = (texture.width() as usize, texture.height() as usize);
    let mut data = vec![0_u8; width * height * 4];
    for row in 0..height {
        let source = &bytes[row * stride..row * stride + width * 4];
        let target = &mut data[row * width * 4..(row + 1) * width * 4];
        for (from, to) in source.chunks_exact(4).zip(target.chunks_exact_mut(4)) {
            let alpha = u32::from(from[3]);
            for channel in 0..3 {
                to[channel] = ((u32::from(from[channel]) * alpha + u32::from(paper[channel]) * (255 - alpha)) / 255) as u8;
            }
            to[3] = 255;
        }
    }
    gdk::MemoryTexture::new(texture.width(), texture.height(), gdk::MemoryFormat::R8g8b8a8, &glib::Bytes::from_owned(data), width * 4).upcast()
}

/// Whether widget point (`x`, `y`) of `view` is on a copy button (so the
/// view's own click handlers, which open pictures, leave it alone).
pub(super) fn on_button(view: &gtk::TextView, x: f64, y: f64) -> bool {
    let mut node = view.pick(x, y, gtk::PickFlags::DEFAULT);
    while let Some(widget) = node {
        if widget.has_css_class("media-copy") {
            return true;
        }
        if widget == *view.upcast_ref::<gtk::Widget>() {
            return false;
        }
        node = widget.parent();
    }
    false
}

/// A small round copy button that appears over the picture under the
/// pointer, at its top-right corner. One click copies a photo; an SVG
/// offers SVG or PNG.
pub(super) fn attach_hover(view: &gtk::TextView, probe: Probe) {
    let button = gtk::Button::builder()
        .child(&gtk::Image::from_icon_name("smd-copy-symbolic"))
        .css_classes(["media-copy"])
        .visible(false)
        // Focus would scroll the note to the button under the pointer.
        .focus_on_click(false)
        .build();
    button.set_cursor_from_name(Some("pointer"));
    button.update_property(&[gtk::accessible::Property::Label(tr("Copy picture"))]);
    crate::glass::tip(&button, tr("Copy picture"));
    view.add_overlay(&button, 0, 0);
    let current: Rc<RefCell<Option<Media>>> = Rc::default();
    let motion = gtk::EventControllerMotion::new();
    let (weak, shown, slot) = (view.downgrade(), button.downgrade(), current.clone());
    motion.connect_motion(move |_, x, y| {
        let (Some(view), Some(button)) = (weak.upgrade(), shown.upgrade()) else { return };
        let found = probe(&view, x, y).filter(|media| !choices(media).is_empty() && media.area.width() >= 48 && media.area.height() >= 32);
        match found {
            Some(media) => {
                let size = 36;
                let (left, top) = (media.area.x() + media.area.width() - size - 10, media.area.y() + 10);
                view.move_overlay(&button, left, top);
                button.set_visible(true);
                slot.replace(Some(media));
            }
            None => {
                // Keep it while the pointer is on the button or its menu.
                if !in_use(&button) {
                    button.set_visible(false);
                    slot.replace(None);
                }
            }
        }
    });
    let (shown, slot) = (button.downgrade(), current.clone());
    motion.connect_leave(move |_| {
        let Some(button) = shown.upgrade() else { return };
        if !in_use(&button) {
            button.set_visible(false);
            slot.replace(None);
        }
    });
    view.add_controller(motion);
    // The button claims its press: otherwise the view also takes it and
    // moves the caret to the picture, scrolling a tall one away under the
    // pointer before the release.
    let press = gtk::GestureClick::new();
    press.set_button(gdk::BUTTON_PRIMARY);
    press.connect_pressed(|gesture, _, _, _| {
        gesture.set_state(gtk::EventSequenceState::Claimed);
    });
    press.connect_released(|gesture, _, x, y| {
        if let Some(button) = gesture.widget().and_downcast::<gtk::Button>().filter(|button| button.contains(x, y)) {
            button.emit_clicked();
        }
    });
    button.add_controller(press);
    button.connect_clicked(move |button| {
        let Some(media) = current.borrow().clone() else { return };
        let options = choices(&media);
        if let [(_, action)] = options.as_slice() {
            run(button.upcast_ref(), &media, action);
            return;
        }
        let menu = gio::Menu::new();
        let actions = gio::SimpleActionGroup::new();
        for (label, name) in options {
            menu.append(Some(label), Some(&format!("media.{name}")));
            let action = gio::SimpleAction::new(name, None);
            let (target, media) = (button.downgrade(), media.clone());
            action.connect_activate(move |_, _| {
                if let Some(button) = target.upgrade() {
                    run(button.upcast_ref(), &media, name);
                }
            });
            actions.add_action(&action);
        }
        button.insert_action_group("media", Some(&actions));
        let popover = gtk::PopoverMenu::from_model(Some(&menu));
        popover.add_css_class("note-context-menu");
        popover.set_has_arrow(false);
        popover.set_parent(button);
        crate::glass::frost(&popover, 19.0, "surface-low");
        popover.connect_closed(|popover| {
            let popover = popover.clone();
            glib::idle_add_local_once(move || {
                let button = popover.parent();
                popover.unparent();
                // The pointer went to the menu, so hide the button unless it is back on it.
                if let Some(button) = button.filter(|button| !button.state_flags().contains(gtk::StateFlags::PRELIGHT)) {
                    button.set_visible(false);
                }
            });
        });
        popover.popup();
    });
}

/// Whether the pointer is on `button`, pressing it, or in its menu (a
/// press grab makes the view see the pointer leave).
fn in_use(button: &gtk::Button) -> bool {
    button.state_flags().intersects(gtk::StateFlags::PRELIGHT | gtk::StateFlags::ACTIVE) || menu_open(button)
}

/// Whether `button`'s choice menu is showing.
fn menu_open(button: &gtk::Button) -> bool {
    let mut child = button.first_child();
    while let Some(widget) = child {
        if widget.is::<gtk::Popover>() && widget.is_visible() {
            return true;
        }
        child = widget.next_sibling();
    }
    false
}

/// A table's cells as GitHub Markdown (formulas as `$…$`, line breaks as
/// `<br>`), the first row as its header.
pub(super) fn table_markdown(rows: &[Vec<Vec<Run>>]) -> String {
    let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
    let mut out = String::new();
    for (index, row) in rows.iter().enumerate() {
        out.push('|');
        for column in 0..columns {
            // A header is bold already: drop the bold its cells carry.
            let cell = row.get(column).map_or(String::new(), |runs| cell_markdown(runs, index == 0));
            out.push(' ');
            out.push_str(cell.trim());
            out.push_str(" |");
        }
        out.push('\n');
        if index == 0 {
            out.push('|');
            out.push_str(&" --- |".repeat(columns));
            out.push('\n');
        }
    }
    out
}

fn cell_markdown(runs: &[Run], header: bool) -> String {
    let mut out = String::new();
    for run in runs {
        let text = match run.kind {
            RunKind::Math => run.source_syntax.clone().unwrap_or_else(|| format!("${}$", run.text)),
            RunKind::DisplayMath => run.source_syntax.clone().unwrap_or_else(|| format!("$${}$$", run.text)),
            RunKind::Code => format!("`{}`", run.text),
            RunKind::Image => format!("![{}]({})", run.text, run.target.as_deref().unwrap_or_default()),
            _ => {
                let mut text = run.text.replace('|', "\\|").replace('\n', "<br>");
                if run.marks & BOLD != 0 && !header && !text.trim().is_empty() {
                    text = format!("**{text}**");
                }
                if run.marks & ITALIC != 0 && !text.trim().is_empty() {
                    text = format!("*{text}*");
                }
                if run.marks & STRIKE != 0 && !text.trim().is_empty() {
                    text = format!("~~{text}~~");
                }
                text
            }
        };
        match (&run.target, run.kind) {
            (Some(target), kind) if kind != RunKind::Image => out.push_str(&format!("[{text}]({target})")),
            _ => out.push_str(&text),
        }
    }
    out
}

/// The same table as HTML, for apps that paste rich text.
pub(super) fn table_html(rows: &[Vec<Vec<Run>>]) -> String {
    let escape = |text: &str| glib::markup_escape_text(text).replace('\n', "<br>");
    let mut out = String::from("<table>\n");
    for (index, row) in rows.iter().enumerate() {
        out.push_str("<tr>");
        let tag = if index == 0 { "th" } else { "td" };
        for cell in row {
            let text: String = cell
                .iter()
                .map(|run| match run.kind {
                    RunKind::Math | RunKind::DisplayMath => run.source_syntax.clone().unwrap_or_else(|| format!("${}$", run.text)),
                    _ => run.text.clone(),
                })
                .collect();
            out.push_str(&format!("<{tag}>{}</{tag}>", escape(text.trim())));
        }
        out.push_str("</tr>\n");
    }
    out.push_str("</table>\n");
    out
}

/// Copy a table: its Markdown (with HTML beside it), or an image of it.
pub(super) fn copy_table(widget: &gtk::Widget, grid: &gtk::Widget, markdown: &str, html: &str, as_image: bool) {
    let copied = if as_image {
        match widget_texture(grid) {
            Some(texture) => {
                widget.clipboard().set_texture(&texture);
                true
            }
            None => false,
        }
    } else {
        let provider = gdk::ContentProvider::new_union(&[
            gdk::ContentProvider::for_bytes("text/html", &glib::Bytes::from(html.as_bytes())),
            gdk::ContentProvider::for_value(&markdown.to_value()),
        ]);
        widget.clipboard().set_content(Some(&provider)).is_ok()
    };
    confirm(widget, copied);
}

/// `widget` drawn at twice its size on the page colour.
fn widget_texture(widget: &gtk::Widget) -> Option<gdk::Texture> {
    let (width, height) = (widget.width(), widget.height());
    if width <= 0 || height <= 0 {
        return None;
    }
    let paper = crate::appearance::Skin::media_look(false).paper;
    let (w, h) = (width as f32 * 2.0, height as f32 * 2.0);
    let snapshot = gtk::Snapshot::new();
    let color = gdk::RGBA::new(f32::from(paper[0]) / 255.0, f32::from(paper[1]) / 255.0, f32::from(paper[2]) / 255.0, 1.0);
    snapshot.append_color(&color, &graphene::Rect::new(0.0, 0.0, w, h));
    snapshot.scale(2.0, 2.0);
    gtk::WidgetPaintable::new(Some(widget)).snapshot(&snapshot, f64::from(width), f64::from(height));
    let node = snapshot.to_node()?;
    let renderer = widget.native()?.renderer()?;
    Some(renderer.render_texture(node, Some(&graphene::Rect::new(0.0, 0.0, w, h))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tables_copy_as_markdown_with_formulas_and_breaks() {
        let blocks = smd_document::rich_presentation("| Kind | Form |\n|---|---|\n| **Finite** | $a$<br>$b \\| c$ |\n| `x` | a\\|b |\n");
        let model = crate::table::Model::from_blocks(&blocks);
        let markdown = table_markdown(model.rows());
        assert!(markdown.starts_with("| Kind | Form |\n| --- | --- |\n"), "{markdown}");
        assert!(markdown.contains("| **Finite** | $a$<br>$b"), "{markdown}");
        assert!(markdown.contains("| `x` | a\\|b |"), "{markdown}");
        let html = table_html(model.rows());
        assert!(html.contains("<th>Kind</th>") && html.contains("$a$<br>$b"), "{html}");
    }
}
