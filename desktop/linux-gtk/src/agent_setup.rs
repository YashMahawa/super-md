//! Settings › AI agents: connect Claude, Codex, Antigravity, Gemini CLI
//! and Cursor to the notes open in Super MD, locally (stdio MCP over the
//! Live Agent Access bridge) or from the cloud (the same MCP server behind
//! a Cloudflare tunnel). Each tab shows its status, one-click configs and a
//! step-by-step guide in a frosted popover.
use crate::agent_clients::{self, Client, CLIENTS};
use crate::cloud_mcp::{self, Mode, Status};
use crate::glass::home_short;
use crate::i18n::tr;
use crate::settings::{card, heading, note};
use gtk::{gio, glib, prelude::*};
use std::cell::RefCell;
use std::rc::Rc;

type Notify = Rc<dyn Fn(&str)>;

pub(super) fn settings_page(notify: Notify) -> gtk::Widget {
    let section = crate::settings::section();
    section.add_css_class("agent-setup");
    section.append(&heading(tr("AI agents")));
    section.append(&note(tr(
        "Let AI agents read and edit the notes open in Super MD through its MCP server: on this computer, or from the web through your own Cloudflare tunnel.",
    )));
    let stack = gtk::Stack::builder()
        .vhomogeneous(false)
        .transition_type(gtk::StackTransitionType::Crossfade)
        .transition_duration(160)
        .build();
    stack.add_named(&local_tab(notify.clone()), Some("local"));
    stack.add_named(&cloud_tab(notify), Some("cloud"));

    let tabs = gtk::Box::builder().spacing(2).homogeneous(true).accessible_role(gtk::AccessibleRole::TabList).build();
    tabs.add_css_class("mode-switcher");
    tabs.add_css_class("settings-modes");
    tabs.update_property(&[gtk::accessible::Property::Label(tr("Connection"))]);
    let mut group: Option<gtk::ToggleButton> = None;
    for (key, label) in [("local", tr("Local MCP")), ("cloud", tr("Cloud MCP"))] {
        let button = gtk::ToggleButton::with_label(label);
        button.set_group(group.as_ref());
        group.get_or_insert_with(|| button.clone());
        button.set_active(key == "local");
        let pages = stack.clone();
        button.connect_toggled(move |button| {
            if button.is_active() {
                pages.set_visible_child_name(key);
            }
        });
        tabs.append(&button);
    }
    let holder = card();
    holder.add_css_class("agent-tabs");
    holder.append(&tabs);
    section.append(&holder);
    section.append(&stack);
    section.upcast()
}

// ── Small pieces ───────────────────────────────────────────────────────────

/// A title over a muted line, filling the row.
fn text_block(title: &str, detail: &str) -> (gtk::Box, gtk::Label) {
    let text = gtk::Box::new(gtk::Orientation::Vertical, 3);
    text.set_hexpand(true);
    text.set_valign(gtk::Align::Center);
    text.append(&gtk::Label::builder().label(title).xalign(0.0).wrap(true).build());
    let detail_label = note(detail);
    detail_label.set_visible(!detail.is_empty());
    text.append(&detail_label);
    (text, detail_label)
}

fn row() -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    row.add_css_class("appearance-row");
    row
}

fn small_button(label: &str) -> gtk::Button {
    let button = gtk::Button::with_label(label);
    button.add_css_class("pill");
    button.add_css_class("agent-action");
    button.set_valign(gtk::Align::Center);
    button
}

/// A Copy button: copies `text()` and says "Copied" for a moment.
fn copy_button(what: &str, text: impl Fn() -> Option<String> + 'static) -> gtk::Button {
    let button = small_button(tr("Copy"));
    button.set_tooltip_text(Some(&trf!("Copy {what}", what = what)));
    crate::glass::install(&button);
    button.connect_clicked(move |button| {
        let Some(text) = text() else { return };
        button.clipboard().set_text(&text);
        button.set_label(tr("Copied"));
        button.add_css_class("copied");
        let weak = button.downgrade();
        glib::timeout_add_local_once(std::time::Duration::from_millis(1600), move || {
            if let Some(button) = weak.upgrade() {
                button.set_label(tr("Copy"));
                button.remove_css_class("copied");
            }
        });
    });
    button
}

/// A status dot: `on`, `busy`, `off` or `error` (its CSS colour).
fn dot() -> gtk::DrawingArea {
    let dot = gtk::DrawingArea::builder().content_width(14).content_height(14).valign(gtk::Align::Center).build();
    dot.add_css_class("agent-dot");
    dot.set_draw_func(|area, cairo, width, height| {
        let color = area.color();
        let (x, y) = (f64::from(width) / 2.0, f64::from(height) / 2.0);
        cairo.set_source_rgba(color.red().into(), color.green().into(), color.blue().into(), 0.22 * f64::from(color.alpha()));
        cairo.arc(x, y, 7.0, 0.0, std::f64::consts::TAU);
        let _ = cairo.fill();
        cairo.set_source_rgba(color.red().into(), color.green().into(), color.blue().into(), color.alpha().into());
        cairo.arc(x, y, 4.5, 0.0, std::f64::consts::TAU);
        let _ = cairo.fill();
    });
    dot
}

fn set_dot(dot: &gtk::DrawingArea, state: &str) {
    for class in ["on", "busy", "off", "error"] {
        dot.remove_css_class(class);
    }
    dot.add_css_class(state);
    dot.queue_draw();
}

/// "Step-by-step guide": numbered steps, each with optional commands, in
/// a frosted popover.
fn guide_button(title: &str, steps: Vec<(String, Vec<String>)>) -> gtk::Button {
    let button = small_button(tr("Step-by-step guide"));
    button.set_halign(gtk::Align::Start);
    button.update_property(&[gtk::accessible::Property::HasPopup(true)]);
    let title = title.to_owned();
    button.connect_clicked(move |button| {
        let popover = gtk::Popover::builder()
            .has_arrow(false)
            .autohide(true)
            .position(gtk::PositionType::Bottom)
            .css_classes(["smd-menu", "agent-guide"])
            .build();
        popover.set_parent(button);
        popover.set_offset(0, 6);
        let column = gtk::Box::new(gtk::Orientation::Vertical, 12);
        column.add_css_class("agent-guide-body");
        column.append(&gtk::Label::builder().label(title.as_str()).xalign(0.0).css_classes(["agent-guide-title"]).build());
        for (index, (text, commands)) in steps.iter().enumerate() {
            let step = gtk::Box::new(gtk::Orientation::Horizontal, 12);
            step.append(
                &gtk::Label::builder()
                    .label((index + 1).to_string())
                    .valign(gtk::Align::Start)
                    .css_classes(["agent-step-number"])
                    .build(),
            );
            let body = gtk::Box::new(gtk::Orientation::Vertical, 6);
            body.set_hexpand(true);
            body.append(
                &gtk::Label::builder()
                    .label(text.as_str())
                    .xalign(0.0)
                    .wrap(true)
                    .wrap_mode(gtk::pango::WrapMode::WordChar)
                    .max_width_chars(52)
                    .build(),
            );
            for command in commands {
                body.append(
                    &gtk::Label::builder()
                        .label(command.as_str())
                        .xalign(0.0)
                        .selectable(true)
                        // Not a tab stop: opening the guide would focus the
                        // first command and show a caret in it.
                        .focusable(false)
                        .wrap(true)
                        .wrap_mode(gtk::pango::WrapMode::WordChar)
                        .max_width_chars(52)
                        .css_classes(["agent-command"])
                        .build(),
                );
            }
            step.append(&body);
            column.append(&step);
        }
        let scroller = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true)
            .max_content_height(520)
            .child(&column)
            .build();
        popover.set_child(Some(&scroller));
        crate::glass::frost(&popover, 23.0, "surface-low");
        popover.connect_closed(|popover| {
            let popover = popover.clone();
            glib::idle_add_local_once(move || popover.unparent());
        });
        popover.popup();
        // Opening focuses the first selectable command; do not select it.
        let first = popover.downgrade();
        glib::idle_add_local_once(move || {
            if let Some(popover) = first.upgrade() {
                popover.grab_focus();
                let mut child = popover.first_child();
                while let Some(widget) = child {
                    if let Some(label) = widget.downcast_ref::<gtk::Label>() {
                        label.select_region(0, 0);
                    }
                    child = widget.first_child().or_else(|| {
                        let mut node = Some(widget.clone());
                        while let Some(current) = node {
                            if let Some(next) = current.next_sibling() {
                                return Some(next);
                            }
                            node = current.parent().filter(|parent| parent != popover.upcast_ref::<gtk::Widget>());
                        }
                        None
                    });
                }
            }
        });
    });
    button
}

/// Run `super-md agent …` without blocking; `done` gets stdout.
fn run_agent(launcher: &std::path::Path, args: &[&str], done: impl FnOnce(Option<String>) + 'static) {
    let launcher_flags = gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_SILENCE;
    let mut argv: Vec<&std::ffi::OsStr> = vec![launcher.as_os_str(), std::ffi::OsStr::new("agent")];
    argv.extend(args.iter().map(std::ffi::OsStr::new));
    match gio::Subprocess::newv(&argv, launcher_flags) {
        Ok(process) => process.communicate_utf8_async(None, gio::Cancellable::NONE, move |result| {
            done(result.ok().and_then(|(out, _)| out.map(|text| text.to_string())));
        }),
        Err(_) => done(None),
    }
}

// ── Local MCP ──────────────────────────────────────────────────────────────

fn local_tab(notify: Notify) -> gtk::Widget {
    let page = gtk::Box::new(gtk::Orientation::Vertical, 12);
    let launcher = agent_clients::launcher();

    let status = card();
    let live = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    live.add_css_class("appearance-row");
    let live_dot = dot();
    set_dot(&live_dot, if crate::agent_bridge::is_running() { "on" } else { "off" });
    live.append(&live_dot);
    let (text, _) = text_block(tr("Live Agent Access"), tr("Share open tabs with MCP clients configured for Super MD"));
    live.append(&text);
    let switch = gtk::Switch::builder().active(crate::agent_bridge::is_running()).valign(gtk::Align::Center).build();
    switch.update_property(&[gtk::accessible::Property::Label(tr("Live Agent Access"))]);
    let live_notify = notify.clone();
    let shown = live_dot.clone();
    switch.connect_active_notify(move |switch| {
        let on = switch.is_active();
        crate::fonts::update_settings(|file| file.set_boolean("Agent", "LiveAccess", on));
        if let Err(error) = crate::agent_bridge::set_enabled(on) {
            live_notify(&trf!("Live Agent Access could not start: {error}", error = error));
        }
        set_dot(&shown, if crate::agent_bridge::is_running() { "on" } else { "off" });
    });
    live.append(&switch);
    status.append(&live);

    let command = row();
    let (text, detail) = text_block(
        tr("MCP command"),
        &launcher.as_ref().map_or_else(
            || tr("Not found. Install Super MD with the one-line installer or a package to get the super-md command.").to_owned(),
            |path| home_short(&path.display().to_string()),
        ),
    );
    command.append(&text);
    status.append(&command);
    if let Some(launcher) = &launcher {
        let detail = detail.downgrade();
        let path = home_short(&launcher.display().to_string());
        run_agent(launcher, &["runtime-status"], move |out| {
            let Some(detail) = detail.upgrade() else { return };
            let extra = match out.as_deref().map(str::trim) {
                Some("ready") => tr("MCP runtime ready."),
                Some("missing") => tr("The MCP runtime installs itself on first use (about 30 MB)."),
                Some("no-python") => tr("Python 3.10 or newer is needed for the MCP server."),
                _ => return,
            };
            detail.set_label(&format!("{path}\n{extra}"));
        });
    }
    page.append(&status);

    // Agents.
    let header = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    header.add_css_class("agent-subhead");
    header.append(&gtk::Label::builder().label(tr("Connect an agent")).xalign(0.0).hexpand(true).css_classes(["settings-strong"]).build());
    header.append(&guide_button(tr("Connect an agent on this computer"), local_steps()));
    page.append(&header);
    let agents = card();
    let installed: Rc<RefCell<Vec<(Client, gtk::Button)>>> = Rc::default();
    for client in CLIENTS {
        let item = row();
        let (text, _) = text_block(
            client.name(),
            &client.config_file().map_or_else(
                || tr("Run the copied command in a terminal").to_owned(),
                |file| home_short(&file.display().to_string()),
            ),
        );
        item.append(&text);
        if let Some(launcher) = launcher.clone() {
            let add = small_button(tr("Add"));
            add.set_visible(false);
            add.set_tooltip_text(Some(&trf!("Add Super MD and its skill to {agent}", agent = client.name())));
            crate::glass::install(&add);
            let notify = notify.clone();
            add.connect_clicked(move |button| {
                button.set_sensitive(false);
                let weak = button.downgrade();
                let notify = notify.clone();
                run_agent(&launcher, &["integrations", "install", "--client", client.key()], move |out| {
                    let reply: Option<serde_json::Value> = out.and_then(|text| serde_json::from_str(&text).ok());
                    let result = reply.as_ref().and_then(|value| value["result"].get(0)).cloned().unwrap_or_default();
                    let error = result["error"].as_str().map(str::to_owned).or_else(|| {
                        (reply.as_ref().and_then(|value| value["ok"].as_bool()) != Some(true))
                            .then(|| tr("The agent tools did not answer.").to_owned())
                    });
                    if let Some(button) = weak.upgrade() {
                        button.set_sensitive(error.is_some());
                        if error.is_none() {
                            button.set_label(tr("Added"));
                        }
                    }
                    match (error, result["mcp"].as_str()) {
                        (Some(error), _) => notify(&trf!("Could not add Super MD to {agent}: {error}", agent = client.name(), error = error)),
                        (None, Some("kept-existing")) => notify(&trf!(
                            "{agent} already has a different super-md server; it was left as it is.",
                            agent = client.name()
                        )),
                        _ => notify(&trf!("Added Super MD to {agent}. Restart it to connect.", agent = client.name())),
                    }
                });
            });
            item.append(&add);
            installed.borrow_mut().push((client, add));
        }
        let copied_launcher = launcher.clone();
        let copy = copy_button(&trf!("the {agent} configuration", agent = client.name()), move || {
            copied_launcher
                .as_ref()
                .map(|launcher| agent_clients::local_config(client, launcher, &agent_clients::sessions_dir()))
        });
        copy.set_sensitive(launcher.is_some());
        item.append(&copy);
        agents.append(&item);
    }
    if let Some(launcher) = &launcher {
        // Offer Add only for agents found here; mark ones already set up.
        run_agent(launcher, &["integrations", "detect"], move |out| {
            let Some(value) = out.and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok()) else { return };
            for (client, button) in installed.borrow().iter() {
                let Some(found) = value["result"]
                    .as_array()
                    .and_then(|items| items.iter().find(|item| item["client"] == client.key()))
                else {
                    continue;
                };
                button.set_visible(found["detected"] == true);
                if found["installed"] == true {
                    button.set_label(tr("Added"));
                    button.set_sensitive(false);
                }
            }
        });
    }
    page.append(&agents);

    // Skill.
    let skill = card();
    let item = row();
    let (text, _) = text_block(
        tr("Super MD skill"),
        tr("Teaches agents to write Super MD notes, diagrams and slides, with its example images. Upload the .zip in Claude (Settings › Capabilities › Skills) or unzip it into ~/.codex/skills."),
    );
    item.append(&text);
    let export = small_button(tr("Export skill .zip…"));
    export.connect_clicked(move |button| export_skill(button, notify.clone()));
    item.append(&export);
    skill.append(&item);
    page.append(&skill);

    let footnote = note(&trf!(
        "MCP clients find this session in {folder}.",
        folder = home_short(&agent_clients::sessions_dir().display().to_string())
    ));
    footnote.add_css_class("agent-intro");
    page.append(&footnote);
    page.upcast()
}

fn local_steps() -> Vec<(String, Vec<String>)> {
    vec![
        (tr("Turn on Live Agent Access above. Agents only see the notes open in Super MD.").to_owned(), vec![]),
        (tr("Press Add next to your agent, or press Copy and paste the configuration into the file shown under its name.").to_owned(), vec![]),
        (tr("Restart the agent so it starts the Super MD MCP server. The first start sets up the MCP runtime once.").to_owned(), vec![]),
        (tr("Optional: export the skill .zip and install it, so the agent writes notes in Super MD’s format.").to_owned(), vec![]),
        (tr("Ask the agent about your notes, for example:").to_owned(), vec![tr("“Summarise the note I have open in Super MD.”").to_owned()]),
    ]
}

fn export_skill(button: &gtk::Button, notify: Notify) {
    let window = button.root().and_downcast::<gtk::Window>();
    let filter = gtk::FileFilter::new();
    filter.add_suffix("zip");
    let dialog = gtk::FileDialog::builder()
        .title(tr("Export skill"))
        .modal(true)
        .accept_label(tr("Export"))
        .default_filter(&filter)
        .initial_name("super-md-skill.zip")
        .build();
    dialog.save(window.as_ref(), gio::Cancellable::NONE, move |result| {
        let Ok(file) = result else { return };
        let Some(mut path) = file.path() else {
            notify(tr("Choose a local folder for the export."));
            return;
        };
        if path.extension().is_none_or(|ext| !ext.eq_ignore_ascii_case("zip")) {
            path.set_extension("zip");
        }
        match agent_clients::write_skill_zip(&path) {
            Ok(()) => notify(&trf!("Exported the skill to {file}", file = home_short(&path.display().to_string()))),
            Err(error) => notify(&trf!("Could not export the skill: {error}", error = error)),
        }
    });
}

// ── Cloud MCP ──────────────────────────────────────────────────────────────

struct CloudWidgets {
    switch: gtk::Switch,
    dot: gtk::DrawingArea,
    detail: gtk::Label,
    access: gtk::Box,
    url: gtk::Label,
    copies: Vec<gtk::Button>,
}

fn cloud_tab(notify: Notify) -> gtk::Widget {
    let page = gtk::Box::new(gtk::Orientation::Vertical, 12);
    let intro = note(tr(
        "Reach the notes open here from claude.ai, ChatGPT or an agent on another computer. There is no Super MD server: a Cloudflare tunnel runs on this computer and forwards to the MCP server, and every request must carry your private token. Off until you turn it on.",
    ));
    intro.add_css_class("agent-intro");
    page.append(&intro);

    let status = card();
    let top = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    top.add_css_class("appearance-row");
    let state_dot = dot();
    top.append(&state_dot);
    let (text, detail) = text_block(tr("Cloud MCP"), "");
    top.append(&text);
    let switch = gtk::Switch::builder().valign(gtk::Align::Center).build();
    switch.update_property(&[gtk::accessible::Property::Label(tr("Cloud MCP"))]);
    top.append(&switch);
    status.append(&top);

    // Tunnel type.
    let kind = gtk::Box::new(gtk::Orientation::Vertical, 10);
    kind.add_css_class("appearance-row");
    kind.append(&gtk::Label::builder().label(tr("Tunnel")).xalign(0.0).build());
    let modes = gtk::Box::builder().spacing(2).homogeneous(true).accessible_role(gtk::AccessibleRole::Group).build();
    modes.add_css_class("mode-switcher");
    modes.add_css_class("settings-modes");
    modes.update_property(&[gtk::accessible::Property::Label(tr("Tunnel"))]);
    let mode_note = note("");
    let named = gtk::Box::new(gtk::Orientation::Vertical, 8);
    let host = gtk::Entry::builder().placeholder_text(tr("Public hostname, e.g. notes.example.com")).text(cloud_mcp::hostname()).build();
    host.update_property(&[gtk::accessible::Property::Label(tr("Public hostname"))]);
    let tunnel_token = gtk::PasswordEntry::builder().show_peek_icon(true).build();
    tunnel_token.set_placeholder_text(Some(if cloud_mcp::has_tunnel_token() {
        tr("Tunnel token saved; paste to replace")
    } else {
        tr("Tunnel token from the Cloudflare dashboard")
    }));
    tunnel_token.update_property(&[gtk::accessible::Property::Label(tr("Tunnel token"))]);
    named.append(&host);
    named.append(&tunnel_token);
    let describe = {
        let (mode_note, named) = (mode_note.clone(), named.clone());
        move |mode: Mode| {
            mode_note.set_label(&match mode {
                Mode::Quick => tr("Free, no account. A new trycloudflare.com address each time you turn Cloud MCP on, so agents need the new address.").to_owned(),
                Mode::Named => trf!(
                    "Your own domain on a free Cloudflare account: a stable address. Point the tunnel’s public hostname at http://localhost:{port}.",
                    port = cloud_mcp::NAMED_PORT
                ),
            });
            named.set_visible(mode == Mode::Named);
        }
    };
    let mut group: Option<gtk::ToggleButton> = None;
    for (mode, label) in [(Mode::Quick, tr("Quick tunnel")), (Mode::Named, tr("Named tunnel"))] {
        let button = gtk::ToggleButton::with_label(label);
        button.set_group(group.as_ref());
        group.get_or_insert_with(|| button.clone());
        button.set_active(cloud_mcp::mode() == mode);
        let describe = describe.clone();
        button.connect_toggled(move |button| {
            if button.is_active() {
                cloud_mcp::set_mode(mode);
                describe(mode);
            }
        });
        modes.append(&button);
    }
    describe(cloud_mcp::mode());
    kind.append(&modes);
    kind.append(&mode_note);
    kind.append(&named);
    status.append(&kind);
    {
        let notify = notify.clone();
        host.connect_changed(move |entry| {
            let text = entry.text();
            let value = text.trim().trim_start_matches("https://").trim_end_matches('/').to_ascii_lowercase();
            cloud_mcp::set_hostname(&value);
            if value.is_empty() || cloud_mcp::valid_hostname(&value) {
                entry.remove_css_class("error");
            } else {
                entry.add_css_class("error");
            }
        });
        let save = move |entry: &gtk::PasswordEntry| {
            let text = entry.text();
            if text.trim().is_empty() {
                return;
            }
            match cloud_mcp::set_tunnel_token(&text) {
                Ok(()) => {
                    entry.set_text("");
                    entry.set_placeholder_text(Some(tr("Tunnel token saved; paste to replace")));
                    notify(tr("Saved the tunnel token."));
                }
                Err(error) => notify(&trf!("Could not save the tunnel token: {error}", error = error)),
            }
        };
        let save_on_enter = save.clone();
        tunnel_token.connect_activate(move |entry| save_on_enter(entry));
        let focus = gtk::EventControllerFocus::new();
        let entry = tunnel_token.downgrade();
        focus.connect_leave(move |_| {
            if let Some(entry) = entry.upgrade() {
                save(&entry);
            }
        });
        tunnel_token.add_controller(focus);
    }

    // cloudflared.
    let tool = row();
    let found = cloud_mcp::cloudflared();
    let (text, _) = text_block(
        "cloudflared",
        &found.as_ref().map_or_else(
            || tr("Not installed. The guide shows how to get it.").to_owned(),
            |path| home_short(&path.display().to_string()),
        ),
    );
    tool.append(&text);
    tool.append(&guide_button(tr("Reach Super MD from the cloud"), cloud_steps()));
    status.append(&tool);
    page.append(&status);

    // Address and token.
    let access = card();
    access.add_css_class("agent-access");
    let url_row = row();
    let (text, url) = text_block(tr("Server URL"), "");
    url.set_selectable(true);
    url.set_wrap_mode(gtk::pango::WrapMode::Char);
    url_row.append(&text);
    let mut copies = Vec::new();
    let copy = copy_button(tr("Server URL"), || match cloud_mcp::status() {
        Status::Online { url } => Some(url),
        _ => None,
    });
    url_row.append(&copy);
    copies.push(copy);
    access.append(&url_row);

    let connector = row();
    let (text, _) = text_block(
        tr("Connector URL"),
        tr("For claude.ai and ChatGPT custom connectors. It contains the token: keep it private."),
    );
    connector.append(&text);
    let copy = copy_button(tr("Connector URL"), || match (cloud_mcp::status(), cloud_mcp::token()) {
        (Status::Online { url }, Ok(token)) => Some(agent_clients::connector_url(&url, &token)),
        _ => None,
    });
    connector.append(&copy);
    copies.push(copy);
    access.append(&connector);

    let token_row = row();
    let (text, token_label) = text_block(tr("Access token"), "••••••••••••••••");
    token_label.set_selectable(true);
    token_label.set_wrap_mode(gtk::pango::WrapMode::Char);
    token_row.append(&text);
    let reveal = small_button(tr("Show"));
    {
        let token_label = token_label.clone();
        reveal.connect_clicked(move |button| {
            if button.label().as_deref() == Some(tr("Show")) {
                token_label.set_label(&cloud_mcp::token().unwrap_or_default());
                button.set_label(tr("Hide"));
            } else {
                token_label.set_label("••••••••••••••••");
                button.set_label(tr("Show"));
            }
        });
    }
    token_row.append(&reveal);
    token_row.append(&copy_button(tr("Access token"), || cloud_mcp::token().ok()));
    access.append(&token_row);

    let renew = row();
    let (text, _) = text_block(
        tr("New token"),
        tr("Every agent that has the old token or connector URL loses access."),
    );
    renew.append(&text);
    let replace = small_button(tr("Replace token"));
    {
        let notify = notify.clone();
        let token_label = token_label.clone();
        let reveal = reveal.clone();
        replace.connect_clicked(move |_| match cloud_mcp::new_token() {
            Ok(_) => {
                token_label.set_label("••••••••••••••••");
                reveal.set_label(tr("Show"));
                notify(tr("Made a new token. Update your agents’ configurations."));
                if matches!(cloud_mcp::status(), Status::Online { .. } | Status::Starting(_)) {
                    cloud_mcp::start();
                }
            }
            Err(error) => notify(&trf!("Could not make a new token: {error}", error = error)),
        });
    }
    renew.append(&replace);
    access.append(&renew);
    page.append(&access);

    // Agent configurations.
    let heading_row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    heading_row.add_css_class("agent-subhead");
    heading_row.append(&gtk::Label::builder().label(tr("Connect an agent")).xalign(0.0).hexpand(true).css_classes(["settings-strong"]).build());
    page.append(&heading_row);
    let agents = card();
    for client in CLIENTS {
        let item = row();
        let detail = match client {
            Client::ClaudeDesktop => tr("Claude Desktop and claude.ai: Settings › Connectors › Add custom connector, then paste the connector URL").to_owned(),
            Client::ClaudeCode => tr("Run the copied command in a terminal").to_owned(),
            _ => client.config_file().map(|file| home_short(&file.display().to_string())).unwrap_or_default(),
        };
        let (text, _) = text_block(client.name(), &detail);
        item.append(&text);
        let copy = copy_button(&trf!("the {agent} configuration", agent = client.name()), move || {
            match (cloud_mcp::status(), cloud_mcp::token()) {
                (Status::Online { url }, Ok(token)) => Some(agent_clients::remote_config(client, &url, &token)),
                _ => None,
            }
        });
        item.append(&copy);
        copies.push(copy);
        agents.append(&item);
    }
    page.append(&agents);

    let widgets = Rc::new(CloudWidgets { switch: switch.clone(), dot: state_dot, detail, access, url, copies });
    show_cloud(&widgets, &cloud_mcp::status());
    let weak = Rc::downgrade(&widgets);
    let page_weak = page.downgrade();
    cloud_mcp::subscribe(move |status| {
        let (Some(widgets), Some(_)) = (weak.upgrade(), page_weak.upgrade()) else { return false };
        show_cloud(&widgets, status);
        true
    });
    // Keep the widgets alive with the page.
    let keep = widgets.clone();
    page.connect_destroy(move |_| {
        let _ = &keep;
    });
    switch.connect_state_set(move |_, on| {
        let running = !matches!(cloud_mcp::status(), Status::Off | Status::Failed(_));
        if on && !running {
            cloud_mcp::start();
        } else if !on && running {
            cloud_mcp::stop();
        }
        glib::Propagation::Proceed
    });
    page.upcast()
}

fn show_cloud(widgets: &CloudWidgets, status: &Status) {
    let (state, text, on) = match status {
        Status::Off => ("off", tr("Off").to_owned(), false),
        Status::Starting(step) => ("busy", step.clone(), true),
        Status::Online { url } => ("on", trf!("Online at {url}", url = url.trim_end_matches("/mcp")), true),
        Status::Failed(reason) => ("error", reason.clone(), false),
    };
    set_dot(&widgets.dot, state);
    widgets.detail.set_label(&text);
    widgets.detail.set_visible(true);
    if widgets.switch.is_active() != on {
        widgets.switch.set_active(on);
    }
    let online = matches!(status, Status::Online { .. });
    if let Status::Online { url } = status {
        widgets.url.set_label(url);
    } else {
        widgets.url.set_label(tr("Appears when Cloud MCP is online"));
    }
    widgets.url.set_visible(true);
    widgets.access.set_sensitive(true);
    for copy in &widgets.copies {
        copy.set_sensitive(online);
    }
}

fn cloud_steps() -> Vec<(String, Vec<String>)> {
    vec![
        (
            tr("Install cloudflared from your distribution or from Cloudflare:").to_owned(),
            vec![
                "Arch: sudo pacman -S cloudflared".to_owned(),
                "Debian/Ubuntu: https://pkg.cloudflare.com".to_owned(),
                "Fedora: https://pkg.cloudflare.com".to_owned(),
                "https://github.com/cloudflare/cloudflared/releases → ~/.local/bin/cloudflared".to_owned(),
            ],
        ),
        (
            tr("Choose Quick tunnel for a free address without an account, or Named tunnel for a stable address on your own domain.").to_owned(),
            vec![],
        ),
        (
            trf!(
                "For a named tunnel, open Cloudflare Zero Trust › Networks › Tunnels, create a tunnel, give it a public hostname that points to http://localhost:{port}, then enter the hostname and the tunnel token here.",
                port = cloud_mcp::NAMED_PORT
            ),
            vec![],
        ),
        (tr("Turn on Cloud MCP and wait until it says Online.").to_owned(), vec![]),
        (
            tr("In claude.ai or ChatGPT, add a custom connector with the connector URL. For other agents, copy their configuration below: it sends the token in a header.").to_owned(),
            vec![],
        ),
        (
            tr("Treat the connector URL and token like a password. Replace the token to cut off every agent that has it, and turn Cloud MCP off when you are done.").to_owned(),
            vec![],
        ),
    ]
}
