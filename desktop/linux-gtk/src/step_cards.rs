//! Interactive step decks (`smd-steps`), as the Qt reader's `StepCards`:
//! one figure at a time with the step title, its description, and
//! previous/next buttons around a slider. Figures stay vector.
use crate::assets::Image;
use crate::i18n::tr;
use crate::formula_texture::{FormulaTexture, VectorTexture};
use gtk::{gdk, glib, prelude::*};
use serde_json::Value;
use std::cell::Cell;
use std::rc::Rc;

struct Deck {
    title: String,
    steps: Vec<Step>,
}

struct Step {
    label: String,
    image: Option<String>,
    description: Option<String>,
    markdown: Option<String>,
    alt: Option<String>,
}

/// The deck, when `source` is valid by the Qt reader's rules.
pub(super) fn valid(source: &str) -> bool {
    parse(source).is_some()
}

fn parse(source: &str) -> Option<Deck> {
    if source.len() > 120_000 {
        return None;
    }
    let value: Value = serde_json::from_str(source).ok()?;
    let title = value["title"].as_str()?.trim().to_owned();
    let raw = value["steps"].as_array()?;
    if title.is_empty() || title.chars().count() > 120 || !(2..=40).contains(&raw.len()) {
        return None;
    }
    let text = |step: &Value, key: &str| step[key].as_str().map(str::to_owned);
    let steps: Vec<Step> = raw
        .iter()
        .map(|step| {
            Some(Step {
                label: text(step, "label").filter(|label| !label.trim().is_empty())?,
                image: text(step, "image"),
                description: text(step, "description"),
                markdown: text(step, "markdown"),
                alt: text(step, "alt"),
            })
        })
        .collect::<Option<_>>()?;
    steps
        .iter()
        .all(|step| step.image.is_some() || step.description.is_some() || step.markdown.is_some() || !step.label.is_empty())
        .then_some(Deck { title, steps })
}

/// Stage height as Qt's `clamp(260px, 42vw, 480px)`, against the column.
fn stage_height(width: i32) -> i32 {
    ((f64::from(width) * 0.42) as i32).clamp(260, 480)
}

fn figure(image: Option<Image>, alt: &str) -> gtk::Widget {
    let picture = gtk::Picture::builder()
        .content_fit(gtk::ContentFit::Contain)
        .can_shrink(true)
        .hexpand(true)
        .vexpand(true)
        .css_classes(["step-cards-figure"])
        .build();
    picture.set_alternative_text(Some(alt));
    let Some(image) = image else { return picture.upcast() };
    let look = crate::appearance::Skin::media_look(image.is_vector());
    if let Some(tree) = image.vector_tree(look) {
        let size = tree.size();
        let paintable = FormulaTexture::vector(VectorTexture::new(
            Rc::new(tree),
            f64::from(size.width()),
            f64::from(size.height()),
        ));
        picture.set_paintable(Some(&paintable));
    } else if let Some(texture) = image.themed(1600.0, 1200.0, 1600 * 1200 * 4, look) {
        picture.set_paintable(Some(&texture));
    }
    picture.upcast()
}

/// Build the deck widget; `resolve` turns an asset target into an image.
pub(super) fn widget(source: &str, resolve: &dyn Fn(&str) -> Option<Image>) -> Option<gtk::Widget> {
    let deck = parse(source)?;
    let count = deck.steps.len();
    let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
    root.add_css_class("step-cards");
    root.set_focusable(true);
    root.update_property(&[gtk::accessible::Property::Label(&trf!("{title} step cards", title = deck.title))]);
    let heading = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    heading.add_css_class("step-cards-heading");
    heading.append(
        &gtk::Label::builder()
            .label(deck.title.trim())
            .xalign(0.0)
            .hexpand(true)
            .wrap(true)
            .css_classes(["step-cards-title"])
            .build(),
    );
    let progress = gtk::Label::builder().css_classes(["step-cards-progress"]).build();
    heading.append(&progress);
    root.append(&heading);
    let step_title = gtk::Label::builder()
        .justify(gtk::Justification::Center)
        .wrap(true)
        .css_classes(["step-cards-step-title"])
        .build();
    root.append(&step_title);
    let stage = gtk::Stack::builder()
        .transition_type(gtk::StackTransitionType::Crossfade)
        .transition_duration(170)
        .vhomogeneous(true)
        .hhomogeneous(true)
        .css_classes(["step-cards-stage"])
        .build();
    let mut has_figure = false;
    for (index, step) in deck.steps.iter().enumerate() {
        let image = step.image.as_deref().and_then(resolve);
        has_figure |= image.is_some();
        let alt = step.alt.as_deref().unwrap_or(&step.label);
        stage.add_named(&figure(image, alt), Some(&index.to_string()));
    }
    stage.set_visible(has_figure);
    root.append(&stage);
    let description = gtk::Label::builder()
        .justify(gtk::Justification::Center)
        .wrap(true)
        .max_width_chars(65)
        .halign(gtk::Align::Center)
        .selectable(true)
        .css_classes(["step-cards-description"])
        .build();
    root.append(&description);
    let controls = gtk::Box::new(gtk::Orientation::Horizontal, 13);
    controls.add_css_class("step-cards-controls");
    let previous = gtk::Button::builder().css_classes(["step-cards-arrow"]).build();
    let previous_row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    // The arrows point the way the row reads (mirrored in RTL).
    let rtl = gtk::Widget::default_direction() == gtk::TextDirection::Rtl;
    let (back, forward) = if rtl { ("›", "‹") } else { ("‹", "›") };
    previous_row.append(&gtk::Label::builder().label(back).css_classes(["step-cards-glyph"]).build());
    previous_row.append(&gtk::Label::new(Some(tr("Previous"))));
    previous.set_child(Some(&previous_row));
    previous.set_tooltip_text(Some(tr("Previous step (←)")));
    let next = gtk::Button::builder().css_classes(["step-cards-arrow"]).build();
    let next_row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    next_row.append(&gtk::Label::new(Some(tr("Next"))));
    next_row.append(&gtk::Label::builder().label(forward).css_classes(["step-cards-glyph"]).build());
    next.set_child(Some(&next_row));
    next.set_tooltip_text(Some(tr("Next step (→)")));
    let slider = crate::slider::Slider::with_range(1.0, count as f64, 1.0);
    slider.set_hexpand(true);
    slider.set_valign(gtk::Align::Center);
    slider.update_property(&[gtk::accessible::Property::Label(tr("Step"))]);
    controls.append(&previous);
    controls.append(&slider);
    controls.append(&next);
    root.append(&controls);

    let steps: Rc<Vec<(String, String)>> = Rc::new(
        deck.steps
            .iter()
            .map(|step| {
                let text = step
                    .description
                    .clone()
                    .or_else(|| step.markdown.clone())
                    .unwrap_or_default();
                (step.label.trim().to_owned(), text)
            })
            .collect(),
    );
    let current = Rc::new(Cell::new(usize::MAX));
    let show: Rc<dyn Fn(usize)> = {
        let (progress, step_title, description, stage, previous, next, slider) = (
            progress.downgrade(),
            step_title.downgrade(),
            description.downgrade(),
            stage.downgrade(),
            previous.downgrade(),
            next.downgrade(),
            slider.downgrade(),
        );
        let steps = steps.clone();
        let current = current.clone();
        Rc::new(move |index: usize| {
            let index = index.min(steps.len() - 1);
            if current.replace(index) == index {
                return;
            }
            let (label, text) = &steps[index];
            if let Some(progress) = progress.upgrade() {
                progress.set_text(&format!("{} / {}", index + 1, steps.len()));
            }
            if let Some(title) = step_title.upgrade() {
                title.set_text(label);
            }
            if let Some(description) = description.upgrade() {
                description.set_text(text);
                description.set_visible(!text.is_empty());
            }
            if let Some(stage) = stage.upgrade() {
                stage.set_visible_child_name(&index.to_string());
            }
            if let Some(button) = previous.upgrade() {
                button.set_sensitive(index > 0);
            }
            if let Some(button) = next.upgrade() {
                button.set_sensitive(index + 1 < steps.len());
            }
            if let Some(slider) = slider.upgrade() {
                if (slider.value() - (index + 1) as f64).abs() > 0.5 {
                    slider.set_value((index + 1) as f64);
                }
            }
        })
    };
    show(0);
    let step = |delta: isize| {
        let show = show.clone();
        let current = current.clone();
        move || {
            let target = current.get() as isize + delta;
            if target >= 0 {
                show(target as usize);
            }
        }
    };
    let back = step(-1);
    previous.connect_clicked(move |_| back());
    let forward = step(1);
    next.connect_clicked(move |_| forward());
    let jump = show.clone();
    slider.connect_value_changed(move |slider| jump((slider.value().round() as usize).saturating_sub(1)));
    let keys = gtk::EventControllerKey::new();
    let (back, forward) = (step(-1), step(1));
    let first = show.clone();
    let last = show.clone();
    keys.connect_key_pressed(move |_, key, _, _| {
        match key {
            gdk::Key::Left | gdk::Key::Page_Up => back(),
            gdk::Key::Right | gdk::Key::Page_Down => forward(),
            gdk::Key::Home => first(0),
            gdk::Key::End => last(usize::MAX),
            _ => return glib::Propagation::Proceed,
        }
        glib::Propagation::Stop
    });
    root.add_controller(keys);
    let click = gtk::GestureClick::new();
    click.connect_pressed(|gesture, _, _, _| {
        if let Some(widget) = gesture.widget() {
            widget.grab_focus();
        }
    });
    root.add_controller(click);
    Some(root.upcast())
}

/// Fit the deck to the reading column.
pub(super) fn resize(deck: &gtk::Widget, width: i32) {
    deck.set_size_request(width.max(1), -1);
    if let Some(stage) = deck
        .first_child()
        .and_then(|heading| heading.next_sibling())
        .and_then(|title| title.next_sibling())
    {
        stage.set_size_request(-1, stage_height(width - 34));
    }
}
