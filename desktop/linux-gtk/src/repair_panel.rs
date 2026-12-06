//! "Review LaTeX repairs", as the Qt `MathRepairPanel`: validated formula,
//! delimiter and Markdown fixes listed for review; nothing changes until
//! they are applied, and the whole apply is one undo step.
use crate::{chrome, DocumentWindow};
use crate::i18n::{n_, tr};
use gtk::{glib, pango, prelude::*};
use smd_document::repair::{suggest_repairs, Repair};
use std::cell::RefCell;
use std::rc::Rc;

/// The engine's repair reasons, translated where they are listed.
const _: [&str; 14] = [
    n_("Collapse repeated math dollar delimiters"),
    n_("Remove stray dollars around LaTeX delimiters"),
    n_("Normalize LaTeX delimiters"),
    n_("Match LaTeX opening and closing delimiters"),
    n_("Remove Markdown escapes inside a formula"),
    n_("Repair formula syntax"),
    n_("Restore copied math dollar delimiters"),
    n_("Enclose a standalone LaTeX environment"),
    n_("Enclose a standalone formula missing dollar signs"),
    n_("Complete an unfinished math dollar delimiter"),
    n_("Restore a missing opening math dollar delimiter"),
    n_("Enclose an inline formula missing dollar signs"),
    n_("Remove bold markers wrapping a heading"),
    n_("Remove chat tracking from a cited link"),
];

fn char_offset(text: &str, byte: usize) -> i32 {
    text[..byte].chars().count() as i32
}

/// Apply `repairs` (made against `text`) to `buffer` as one user action.
pub(super) fn apply(buffer: &gtk::TextBuffer, text: &str, repairs: &[&Repair]) -> usize {
    let mut ordered: Vec<&&Repair> = repairs.iter().collect();
    ordered.sort_by_key(|repair| std::cmp::Reverse(repair.from));
    let mut applied = 0;
    buffer.begin_user_action();
    for repair in ordered {
        if text.get(repair.from..repair.to) != Some(repair.before.as_str()) {
            continue;
        }
        let mut start = buffer.iter_at_offset(char_offset(text, repair.from));
        let mut end = buffer.iter_at_offset(char_offset(text, repair.to));
        if buffer.text(&start, &end, true).as_str() != repair.before {
            continue;
        }
        buffer.delete(&mut start, &mut end);
        buffer.insert(&mut start, &repair.after);
        applied += 1;
    }
    buffer.end_user_action();
    applied
}

fn code_label(text: &str) -> gtk::Label {
    gtk::Label::builder()
        .label(text)
        .xalign(0.0)
        .wrap(true)
        .wrap_mode(pango::WrapMode::WordChar)
        .selectable(true)
        .css_classes(["repair-code"])
        .build()
}

pub(super) fn present(document: &Rc<DocumentWindow>, root: &gtk::Overlay) {
    let text = document.source_text();
    let repairs = Rc::new(suggest_repairs(&text));
    let chosen = Rc::new(RefCell::new(vec![true; repairs.len()]));
    let body = gtk::Box::new(gtk::Orientation::Vertical, 14);
    body.add_css_class("repair-panel");
    let count = gtk::Label::builder().xalign(0.0).css_classes(["repair-count"]).build();
    body.append(&count);
    body.append(
        &gtk::Label::builder()
            .label(if repairs.is_empty() {
                tr("No safe repairs found. Ambiguous prose or unsupported TeX commands need manual review.")
            } else {
                tr("Review validated formula, delimiter and Markdown changes before applying. Code, links and currency are protected.")
            })
            .xalign(0.0)
            .wrap(true)
            .css_classes(["repair-intro"])
            .build(),
    );
    let list = gtk::Box::new(gtk::Orientation::Vertical, 10);
    let checks: Rc<RefCell<Vec<gtk::CheckButton>>> = Rc::new(RefCell::new(Vec::new()));
    let apply_button = gtk::Button::new();
    apply_button.add_css_class("pill");
    apply_button.add_css_class("suggested-action");
    let refresh = {
        let chosen = chosen.clone();
        let count = count.clone();
        let apply_button = apply_button.clone();
        let total = repairs.len();
        Rc::new(move || {
            let selected = chosen.borrow().iter().filter(|&&on| on).count();
            count.set_text(&trf!("{selected} of {total} selected", selected = selected, total = total));
            apply_button.set_label(&if selected == 1 { tr("Apply 1 repair").to_owned() } else { trf!("Apply {count} repairs", count = selected) });
            apply_button.set_sensitive(selected > 0);
        })
    };
    for (index, repair) in repairs.iter().enumerate() {
        let item = gtk::Box::new(gtk::Orientation::Vertical, 8);
        item.add_css_class("repair-item");
        let check = gtk::CheckButton::new();
        check.set_active(true);
        check.update_property(&[gtk::accessible::Property::Label(&trf!("Apply repair {number}", number = index + 1))]);
        let heading = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        heading.append(&check);
        let titles = gtk::Box::new(gtk::Orientation::Vertical, 2);
        titles.append(&gtk::Label::builder().label(tr(repair.reason)).xalign(0.0).wrap(true).css_classes(["repair-reason"]).build());
        let line = text[..repair.from].matches('\n').count() + 1;
        titles.append(&gtk::Label::builder().label(trf!("Line {line}", line = line)).xalign(0.0).css_classes(["repair-line"]).build());
        heading.append(&titles);
        item.append(&heading);
        item.append(&code_label(&repair.after));
        let original = gtk::Revealer::builder()
            .transition_type(gtk::RevealerTransitionType::SlideDown)
            .child(&code_label(&repair.before))
            .build();
        let toggle = gtk::Button::with_label(tr("Original source"));
        toggle.add_css_class("repair-toggle");
        let revealer = original.clone();
        toggle.connect_clicked(move |button| {
            let open = !revealer.reveals_child();
            revealer.set_reveal_child(open);
            button.set_label(if open { tr("Hide original") } else { tr("Original source") });
        });
        toggle.set_halign(gtk::Align::Start);
        item.append(&toggle);
        item.append(&original);
        let state = chosen.clone();
        let update = refresh.clone();
        check.connect_toggled(move |check| {
            state.borrow_mut()[index] = check.is_active();
            update();
        });
        checks.borrow_mut().push(check);
        list.append(&item);
    }
    if !repairs.is_empty() {
        let selection = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        for (label, on) in [(tr("Select all"), true), (tr("Select none"), false)] {
            let button = gtk::Button::with_label(label);
            button.add_css_class("pill");
            let checks = checks.clone();
            button.connect_clicked(move |_| {
                for check in checks.borrow().iter() {
                    check.set_active(on);
                }
            });
            selection.append(&button);
        }
        body.append(&selection);
        let scroll = gtk::ScrolledWindow::builder()
            .child(&list)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true)
            .max_content_height((root.height() - 320).clamp(200, 620))
            .build();
        body.append(&scroll);
    }
    let footer = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    footer.append(
        &gtk::Label::builder()
            .label(tr("No changes until you apply"))
            .hexpand(true)
            .xalign(0.0)
            .css_classes(["repair-line"])
            .build(),
    );
    footer.append(&apply_button);
    body.append(&footer);
    refresh();
    let close = chrome::dialog(root, tr("Review LaTeX repairs"), &body, chrome::DialogSize::Centered(760), || {});
    let weak = Rc::downgrade(document);
    apply_button.connect_clicked(move |_| {
        let Some(document) = weak.upgrade() else { return };
        let selected: Vec<&Repair> = repairs
            .iter()
            .zip(chosen.borrow().iter())
            .filter_map(|(repair, &on)| on.then_some(repair))
            .collect();
        let current = document.source_text();
        if current != text {
            document.notify_text(tr("The note changed. Open the review again to see current repairs."));
            close();
            return;
        }
        let applied = apply(&document.source_buffer(), &text, &selected);
        close();
        document.refresh_reader();
        let message = if applied == 1 { tr("Applied 1 repair.").to_owned() } else { trf!("Applied {count} repairs.", count = applied) };
        glib::idle_add_local_once(move || document.notify_text(&message));
    });
}
