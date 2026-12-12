//! Python cells, as in the Qt reader: a ```` ```python ```` fence gets a Run
//! button, and the cell's printed output and Matplotlib figures appear inside
//! its box. Nothing runs on open or export, only after Run; local Python is
//! trusted user code, not a sandbox. The runner script is the Qt app's, so a
//! cell behaves the same in both editions.

use gtk::prelude::*;
use crate::i18n::tr;
use gtk::{gio, glib};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

const MAX_CODE: usize = 200_000;
const TIMEOUT: Duration = Duration::from_secs(90);
const MAX_FIGURES: usize = 16;

/// Runs inside the chosen interpreter and reports through files.
const RUNNER: &str = r#"
import sys
# The runner's own imports must not come from the note's folder (`python -c`
# puts the working directory first on sys.path); the cell's code may.
_cell_path = [entry for entry in sys.path if entry in ("", ".")]
sys.path[:] = [entry for entry in sys.path if entry not in ("", ".")]
import json, io, base64, contextlib, traceback
source_path, result_path = sys.argv[-2], sys.argv[-1]
with open(source_path, encoding="utf-8") as handle:
    payload = json.load(handle)
out = io.StringIO(); err = io.StringIO(); images = []; ok = True; plt = None; missing = None
try:
    try:
        import matplotlib
        matplotlib.use("Agg")
        import matplotlib.pyplot as plt
    except ImportError:
        plt = None
    sys.path[:0] = _cell_path
    with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
        exec(compile(payload["code"], "<Reze cell>", "exec"), {"__name__": "__main__"})
    if plt is not None:
        for number in plt.get_fignums()[:16]:
            data = io.BytesIO()
            plt.figure(number).savefig(data, format="svg", bbox_inches="tight")
            if data.tell() <= 8000000:
                images.append("data:image/svg+xml;base64," + base64.b64encode(data.getvalue()).decode())
except BaseException as error:
    ok = False
    frames = [frame for frame in traceback.extract_tb(error.__traceback__) if frame.filename == "<Reze cell>"]
    lines = payload["code"].splitlines()
    for frame in frames:
        text = lines[frame.lineno - 1].strip() if frame.lineno and frame.lineno <= len(lines) else ""
        err.write(f"Line {frame.lineno}" + (f": {text}" if text else "") + "\n")
    if isinstance(error, ModuleNotFoundError) and error.name:
        missing = error.name.split(".")[0]
    err.write("".join(traceback.format_exception_only(type(error), error)))
finally:
    if plt is not None:
        try: plt.close("all")
        except Exception: pass
with open(result_path, "w", encoding="utf-8") as handle:
    json.dump({"stdout": out.getvalue()[:200000], "stderr": err.getvalue()[:200000], "images": images, "ok": ok, "missing": missing}, handle)
"#;

/// Credentials the app may have inherited that Python cells must not see.
pub(crate) const SECRET_ENV: [&str; 3] = ["SUPERMD_MCP_TOKEN", "REZE_MCP_TOKEN", "TUNNEL_TOKEN"];

pub(super) struct Output {
    pub stdout: String,
    pub stderr: String,
    /// SVG documents, one per figure.
    pub figures: Vec<String>,
    pub ok: bool,
    /// The top-level module a ModuleNotFoundError named.
    pub missing: Option<String>,
}

/// The interpreter chosen in Settings › Python, if any.
fn chosen() -> Option<String> {
    let file = glib::KeyFile::new();
    let _ = file.load_from_file(crate::fonts::settings_path(), glib::KeyFileFlags::NONE);
    file.string("Python", "Interpreter")
        .map(|value| value.to_string())
        .ok()
        .filter(|value| !value.trim().is_empty())
}

/// The interpreter cells run with: the chosen one, else Reze's own when
/// installed, else `python3` on PATH.
pub(super) fn interpreter() -> String {
    chosen()
        .or_else(|| crate::python_env::own_installed().then(|| crate::python_env::own_root().join("env/bin/python3").to_string_lossy().into_owned()))
        .unwrap_or_else(|| "python3".to_owned())
}

fn set_interpreter(path: &str) {
    crate::fonts::update_settings(|file| file.set_string("Python", "Interpreter", path));
}

/// The environment Qt gives cells: no inherited Python paths, UTF-8 output
/// and a non-interactive Matplotlib backend.
fn launcher(cwd: &Path) -> gio::SubprocessLauncher {
    let launcher = gio::SubprocessLauncher::new(
        gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_PIPE,
    );
    // Only async-signal-safe calls between fork and exec.
    launcher.set_child_setup(|| unsafe {
        if libc::setpgid(0, 0) != 0 { libc::_exit(127); }
    });
    prepare_env(&launcher);
    launcher.set_cwd(cwd);
    launcher
}

fn prepare_env(launcher: &gio::SubprocessLauncher) {
    for key in ["PYTHONHOME", "PYTHONPATH", "PYTHONSTARTUP", "PYTHONINSPECT"] {
        launcher.unsetenv(key);
    }
    // Cells are the person's code, but never hand them an agent credential.
    for key in SECRET_ENV {
        launcher.unsetenv(key);
    }
    launcher.setenv("PYTHONIOENCODING", "utf-8", true);
    launcher.setenv("MPLBACKEND", "Agg", true);
}

/// A running cell; `stop` ends it early.
pub(super) struct Running {
    group: Option<Rc<crate::python_group::Group>>,
}

impl Running {
    pub(super) fn stop(&self) {
        if let Some(group) = &self.group { group.stop(); }
    }
}

/// Run `code` and call `done` on the main loop with its output or a short
/// reason it could not run.
pub(super) fn run(
    code: &str,
    cwd: Option<&Path>,
    done: impl FnOnce(Result<Output, String>) + 'static,
) -> Option<Running> {
    if code.len() > MAX_CODE {
        done(Err(tr("Python cell exceeds 200 KB").to_owned()));
        return None;
    }
    let folder = match tempfile::Builder::new().prefix("supermd-cell-").tempdir() {
        Ok(folder) => folder,
        Err(error) => {
            done(Err(trf!("Could not prepare the cell: {error}", error = error)));
            return None;
        }
    };
    let source = folder.path().join("cell.json");
    let result = folder.path().join("result.json");
    let payload = serde_json::json!({ "code": code }).to_string();
    if let Err(error) = std::fs::write(&source, payload) {
        done(Err(trf!("Could not prepare the cell: {error}", error = error)));
        return None;
    }
    let cwd = cwd.filter(|path| path.is_dir()).unwrap_or(folder.path()).to_path_buf();
    let executable = interpreter();
    let argv = [
        std::ffi::OsStr::new(&executable),
        std::ffi::OsStr::new("-c"),
        std::ffi::OsStr::new(RUNNER),
        source.as_os_str(),
        result.as_os_str(),
    ];
    let process = match launcher(&cwd).spawn(&argv) {
        Ok(process) => process,
        Err(error) => {
            done(Err(if error.matches(gio::IOErrorEnum::NotFound) || chosen().is_none() {
                tr("Python isn't set up yet.").to_owned()
            } else {
                trf!(
                    "Could not start {executable}: {error}. Choose an interpreter in Settings › Python.",
                    executable = executable,
                    error = error.message()
                )
            }));
            return None;
        }
    };
    // GLib returns no identifier if the child has already been reaped.
    let group = process.identifier().and_then(|id| id.parse().ok())
        .map(|pid| Rc::new(crate::python_group::Group::new(pid)));
    // A helper may keep stdout open even after the interpreter exits.
    // Watch the leader independently of communicate_utf8_async.
    let finished = group.clone();
    process.wait_async(gio::Cancellable::NONE, move |_| { if let Some(group) = finished { group.stop(); } });
    let timer = {
        let timeout = group.clone();
        glib::timeout_add_local_once(TIMEOUT, move || { if let Some(group) = timeout { group.stop(); } })
    };
    let timer = Rc::new(RefCell::new(Some(timer)));
    let waiting = process.clone();
    process.communicate_utf8_async(None, gio::Cancellable::NONE, move |outcome| {
        if let Some(timer) = timer.borrow_mut().take() {
            if glib::MainContext::default().find_source_by_id(&timer).is_some() {
                timer.remove();
            }
        }
        // Keep the folder alive until the result is read.
        let _folder = folder;
        let stderr_tail = outcome
            .ok()
            .and_then(|(_, stderr)| stderr.map(|text| text.to_string()))
            .unwrap_or_default();
        if waiting.has_signaled() {
            done(Err(tr("Python cell stopped.").to_owned()));
            return;
        }
        let Ok(text) = std::fs::read_to_string(&result) else {
            let reason = stderr_tail.trim();
            let reason = &reason[reason.ceil_char_boundary(reason.len().saturating_sub(2000))..];
            done(Err(if reason.is_empty() { tr("Python exited without a result.").to_owned() } else { reason.to_owned() }));
            return;
        };
        done(parse(&text));
    });
    Some(Running { group })
}

fn parse(text: &str) -> Result<Output, String> {
    let value: serde_json::Value = serde_json::from_str(text).map_err(|_| tr("The cell's result was unreadable.").to_owned())?;
    let field = |name: &str| value.get(name).and_then(|value| value.as_str()).unwrap_or("").to_owned();
    use base64::Engine;
    let figures = value
        .get("images")
        .and_then(|images| images.as_array())
        .map(|images| {
            images
                .iter()
                .filter_map(|image| image.as_str()?.strip_prefix("data:image/svg+xml;base64,"))
                .filter_map(|data| base64::engine::general_purpose::STANDARD.decode(data).ok())
                .filter_map(|bytes| String::from_utf8(bytes).ok())
                .take(MAX_FIGURES)
                .collect()
        })
        .unwrap_or_default();
    Ok(Output {
        stdout: field("stdout"),
        stderr: field("stderr"),
        figures,
        ok: value.get("ok").and_then(|ok| ok.as_bool()).unwrap_or(false),
        missing: value.get("missing").and_then(|name| name.as_str()).filter(|name| !name.is_empty()).map(str::to_owned),
    })
}

/// Fill the cell's output area (`.cell-output`).
pub(super) fn show(area: &gtk::Box, result: Result<Output, String>, width: i32) {
    while let Some(child) = area.first_child() {
        area.remove(&child);
    }
    let text = |content: &str, failed: bool| {
        let label = gtk::Label::builder()
            .label(content.trim_end())
            .xalign(0.0)
            .wrap(true)
            .wrap_mode(gtk::pango::WrapMode::WordChar)
            .selectable(true)
            .css_classes(["cell-text"])
            .build();
        if failed {
            label.add_css_class("failed");
        }
        label
    };
    match result {
        Err(reason) => {
            area.add_css_class("failed");
            area.append(&text(&reason, true));
            if reason == tr("Python isn't set up yet.") {
                let setup = gtk::Button::with_label(tr("Set up Python"));
                setup.add_css_class("cell-action");
                setup.set_halign(gtk::Align::Start);
                setup.connect_clicked(|button| crate::settings::open_at(button, "python"));
                area.append(&setup);
            }
        }
        Ok(output) => {
            area.remove_css_class("failed");
            if !output.ok {
                area.add_css_class("failed");
            }
            if !output.stdout.is_empty() {
                area.append(&text(&output.stdout, false));
            }
            if let Some(module) = &output.missing {
                area.append(&text(&trf!("{name} isn't installed for this Python.", name = module), true));
                area.append(&install_missing(module));
            } else if !output.stderr.is_empty() {
                area.append(&text(&output.stderr, !output.ok));
            }
            for svg in output.figures {
                // Matplotlib's own size (6.4 by 4.8 in), narrowed to the cell.
                let Ok(tree) = resvg::usvg::Tree::from_str(&svg, &resvg::usvg::Options::default()) else {
                    continue;
                };
                let (natural, tall) = (f64::from(tree.size().width()), f64::from(tree.size().height()));
                let shown = natural.min(f64::from((width - 30).max(160)));
                let high = (tall * shown / natural.max(1.0)).round();
                let image = crate::assets::Image::Svg(svg.into());
                let look = crate::appearance::Skin::media_look(true);
                let Some(texture) = image.themed(shown * 2.0, high * 2.0, 32 * 1024 * 1024, look) else {
                    continue;
                };
                let picture = gtk::Picture::for_paintable(&texture);
                picture.set_content_fit(gtk::ContentFit::Contain);
                picture.set_can_shrink(true);
                picture.set_halign(gtk::Align::Start);
                picture.set_size_request(shown as i32, high as i32);
                picture.add_css_class("cell-figure");
                area.append(&picture);
            }
            if area.first_child().is_none() {
                area.append(&text(tr("The cell ran without output."), false));
            }
        }
    }
    area.set_visible(true);
}

/// "Install numpy" under a cell that could not import it: installs into
/// the cell's Python, or opens Settings › Python when that Python takes no
/// packages (PEP 668, no pip).
fn install_missing(module: &str) -> gtk::Widget {
    use crate::python_env as env;
    let package = env::package_for_module(module).to_owned();
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    let button = gtk::Button::with_label(&trf!("Install {name}", name = package));
    button.add_css_class("cell-action");
    let status = gtk::Label::builder().xalign(0.0).wrap(true).css_classes(["cell-text"]).build();
    row.append(&button);
    row.append(&status);
    button.connect_clicked(move |button| {
        button.set_sensitive(false);
        status.set_label(&trf!("Installing {name}…", name = package));
        let python = PathBuf::from(interpreter());
        let (name, label, again) = (package.clone(), status.clone(), button.clone());
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        env::spawn(
            button,
            move |report| {
                let Some(found) = which_python(&python).and_then(|path| env::probe(&path)) else {
                    return Err(None);
                };
                if found.managed || !found.pip {
                    return Err(None);
                }
                env::pip(&found.path, &["install", &name], &cancel, report).map_err(Some)?;
                let version = env::packages(&found.path)
                    .into_iter()
                    .find(|(installed, _)| installed.eq_ignore_ascii_case(&name) || installed.replace('_', "-").eq_ignore_ascii_case(&name))
                    .map(|(_, version)| version)
                    .unwrap_or_default();
                Ok(version)
            },
            |_| {},
            move |result: Result<String, Option<String>>| match result {
                Ok(version) => {
                    label.set_label(&trf!("{name} {version} installed.", name = package_name(&again), version = version));
                    again.set_visible(false);
                }
                Err(None) => {
                    label.set_label("");
                    again.set_sensitive(true);
                    crate::settings::open_at(&again, "python");
                }
                Err(Some(_)) => {
                    label.set_label(&trf!("Couldn't install {name}.", name = package_name(&again)));
                    again.set_sensitive(true);
                }
            },
        );
    });
    row.upcast()
}

/// The package an "Install <name>" button names.
fn package_name(button: &gtk::Button) -> String {
    button.label().map(|label| label.rsplit(' ').next().unwrap_or_default().to_owned()).unwrap_or_default()
}

/// A bare command name (`python3`) as its path on PATH.
fn which_python(python: &Path) -> Option<PathBuf> {
    if python.components().count() > 1 {
        return Some(python.to_path_buf());
    }
    std::env::split_paths(&std::env::var_os("PATH")?).map(|dir| dir.join(python)).find(|path| path.is_file())
}

/// Settings › Python: which Python runs cells, Reze's own on request, and
/// its packages. The same page as on Windows and Android.
pub(super) fn settings_page() -> gtk::Widget {
    let section = crate::settings::section();
    section.append(&crate::settings::heading(tr("Python")));
    section.append(&crate::settings::note(tr(
        "Run Python code blocks in your notes. Reze uses a Python you already have, or installs one only if you ask.",
    )));
    section.append(&crate::settings::heading(tr("Python to use")));
    let page = Rc::new(Page {
        list: crate::settings::card(),
        setup: gtk::Box::new(gtk::Orientation::Vertical, 10),
        packages: gtk::Box::new(gtk::Orientation::Vertical, 10),
        found: RefCell::default(),
        busy: Default::default(),
        notice: RefCell::default(),
    });
    page.list.set_spacing(4);
    section.append(&page.list);
    section.append(&page.setup);
    section.append(&crate::settings::heading(tr("Packages")));
    section.append(&page.packages);
    section.append(&crate::settings::note(tr("Local Python is not sandboxed. Only run cells from notes you trust.")));
    page.discover();
    // The page lives as long as its widgets (the handlers hold it weakly).
    section.connect_destroy(move |_| {
        if let Some(stop) = page.busy.borrow().as_ref() {
            stop.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    });
    section.upcast()
}

struct Page {
    list: gtk::Box,
    /// Choose another, install and remove Reze's Python, with progress.
    setup: gtk::Box,
    packages: gtk::Box,
    found: RefCell<Vec<crate::python_env::Interpreter>>,
    /// Set to stop the running install.
    busy: RefCell<Option<std::sync::Arc<std::sync::atomic::AtomicBool>>>,
    /// A result to show once the list is redrawn ("Python 3.13 is ready.").
    notice: RefCell<Option<String>>,
}

/// A settings card holding one tile; returns the tile to fill.
fn tile(parent: &gtk::Box) -> gtk::Box {
    let card = crate::settings::card();
    let row = gtk::Box::new(gtk::Orientation::Vertical, 10);
    row.add_css_class("appearance-row");
    row.add_css_class("python-tile");
    card.append(&row);
    parent.append(&card);
    row
}

fn clear(widget: &gtk::Box) {
    while let Some(child) = widget.first_child() {
        widget.remove(&child);
    }
}

fn button_row() -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    row.add_css_class("python-actions");
    row
}

fn text_button(label: &str) -> gtk::Button {
    let button = gtk::Button::with_label(label);
    button.add_css_class("settings-text-button");
    button
}

impl Page {
    /// Look for every Python (off the main thread) and redraw.
    fn discover(self: &Rc<Self>) {
        clear(&self.list);
        clear(&self.packages);
        let looking = crate::settings::note(tr("Looking for Python…"));
        looking.set_margin_start(12);
        self.list.append(&looking);
        let folder = crate::python_env::spawn_folder();
        let page = Rc::downgrade(self);
        crate::python_env::spawn(
            &self.list,
            move |_| crate::python_env::discover(folder.as_deref()),
            |_| {},
            move |found| {
                if let Some(page) = page.upgrade() {
                    page.found.replace(found);
                    page.draw();
                }
            },
        );
    }

    /// The interpreter in use: the saved choice, else Reze's own, else the
    /// first found.
    fn current(&self) -> Option<crate::python_env::Interpreter> {
        let found = self.found.borrow();
        let want = interpreter();
        let resolved = which_python(Path::new(&want)).unwrap_or_else(|| PathBuf::from(&want));
        found
            .iter()
            .find(|python| python.path == resolved)
            .or_else(|| {
                let real = std::fs::canonicalize(&resolved).ok()?;
                found.iter().find(|python| std::fs::canonicalize(&python.path).ok().as_ref() == Some(&real))
            })
            .or_else(|| chosen().is_none().then(|| found.first()).flatten())
            .cloned()
    }

    fn draw(self: &Rc<Self>) {
        clear(&self.list);
        clear(&self.setup);
        let current = self.current();
        let found = self.found.borrow().clone();
        if found.is_empty() {
            self.list.set_visible(false);
            let empty = tile(&self.setup);
            empty.append(&gtk::Label::builder().label(tr("No Python found")).xalign(0.0).css_classes(["choice-title"]).build());
            empty.append(&crate::settings::note(tr(
                "Install Python to run code blocks. It's a one-time 25 MB download, and nothing changes elsewhere on your computer.",
            )));
            let install = gtk::Button::with_label(tr("Install Python"));
            install.add_css_class("suggested-action");
            install.set_halign(gtk::Align::Start);
            let page = Rc::downgrade(self);
            install.connect_clicked(move |_| {
                if let Some(page) = page.upgrade() {
                    page.install();
                }
            });
            empty.append(&install);
        } else {
            self.list.set_visible(true);
            let mut group: Option<gtk::ToggleButton> = None;
            for python in &found {
                let (title, detail) = python.label();
                let content = gtk::Box::new(gtk::Orientation::Horizontal, 14);
                let words = gtk::Box::new(gtk::Orientation::Vertical, 2);
                words.set_hexpand(true);
                words.append(&gtk::Label::builder().label(&title).xalign(0.0).css_classes(["choice-title"]).build());
                words.append(
                    &gtk::Label::builder()
                        .label(&detail)
                        .xalign(0.0)
                        .ellipsize(gtk::pango::EllipsizeMode::Middle)
                        .css_classes(["choice-detail"])
                        .build(),
                );
                let mark = gtk::Image::from_icon_name("object-select-symbolic");
                mark.add_css_class("choice-mark");
                content.append(&words);
                content.append(&mark);
                let choice = gtk::ToggleButton::builder().child(&content).build();
                choice.add_css_class("choice-row");
                choice.set_group(group.as_ref());
                group.get_or_insert_with(|| choice.clone());
                choice.set_active(current.as_ref().is_some_and(|current| current.path == python.path));
                choice.update_property(&[gtk::accessible::Property::Label(&format!("{title}, {detail}"))]);
                let (path, page) = (python.path.clone(), Rc::downgrade(self));
                choice.connect_toggled(move |choice| {
                    if choice.is_active() {
                        set_interpreter(&path.to_string_lossy());
                        if let Some(page) = page.upgrade() {
                            page.draw_packages();
                        }
                    }
                });
                self.list.append(&choice);
            }
        }
        let actions = button_row();
        let browse = text_button(tr("Choose another Python…"));
        let page = Rc::downgrade(self);
        browse.connect_clicked(move |button| {
            if let Some(page) = page.upgrade() {
                page.browse(button);
            }
        });
        actions.append(&browse);
        if crate::python_env::own_installed() {
            let remove = text_button(tr("Remove Reze's Python"));
            let page = Rc::downgrade(self);
            remove.connect_clicked(move |_| {
                if crate::python_env::remove_own().is_ok() && chosen().is_some_and(|path| Path::new(&path).starts_with(crate::python_env::own_root().parent().unwrap_or(Path::new("/")))) {
                    crate::fonts::update_settings(|file| {
                        let _ = file.remove_key("Python", "Interpreter");
                    });
                }
                if let Some(page) = page.upgrade() {
                    page.discover();
                }
            });
            actions.append(&remove);
        }
        self.setup.append(&actions);
        if let Some(notice) = self.notice.take() {
            self.setup.append(&crate::settings::note(&notice));
        }
        self.draw_packages();
    }

    /// "Choose another Python…": any python executable.
    fn browse(self: &Rc<Self>, button: &gtk::Button) {
        let Some(window) = button.root().and_downcast::<gtk::Window>() else { return };
        let dialog = gtk::FileDialog::builder().title(tr("Choose another Python…")).modal(true).build();
        let page = Rc::downgrade(self);
        dialog.open(Some(&window), gio::Cancellable::NONE, move |result| {
            let Some(path) = result.ok().and_then(|file| file.path()) else { return };
            let Some(page) = page.upgrade() else { return };
            let weak = Rc::downgrade(&page);
            crate::python_env::spawn(
                &page.list,
                move |_| crate::python_env::probe(&path),
                |_| {},
                move |found| {
                    let Some(page) = weak.upgrade() else { return };
                    match found {
                        Some(python) => {
                            set_interpreter(&python.path.to_string_lossy());
                            let known = page.found.borrow().iter().any(|known| known.path == python.path);
                            if !known {
                                page.found.borrow_mut().push(python);
                            }
                            page.draw();
                        }
                        None => {
                            page.setup.append(&crate::settings::note(tr("That file isn't a working Python.")));
                        }
                    }
                },
            );
        });
    }

    /// One-click install of Reze's own Python, with progress and Cancel.
    fn install(self: &Rc<Self>) {
        clear(&self.setup);
        let card = tile(&self.setup);
        let label = gtk::Label::builder().label(trf!("Installing Python… {percent}%", percent = 0)).xalign(0.0).build();
        let bar = gtk::ProgressBar::new();
        let cancel_button = text_button(tr("Cancel"));
        cancel_button.set_halign(gtk::Align::Start);
        card.append(&label);
        card.append(&bar);
        card.append(&cancel_button);
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        self.busy.replace(Some(cancel.clone()));
        let stop = cancel.clone();
        cancel_button.connect_clicked(move |button| {
            stop.store(true, std::sync::atomic::Ordering::Relaxed);
            button.set_sensitive(false);
        });
        let (shown, progress) = (label.clone(), bar.clone());
        let page = Rc::downgrade(self);
        crate::python_env::spawn(
            &self.setup,
            move |report| crate::python_env::install_python(&cancel, report),
            move |step| {
                if let crate::python_env::Progress::Download(fraction) = step {
                    progress.set_fraction(fraction);
                    shown.set_label(&trf!("Installing Python… {percent}%", percent = (fraction * 100.0).round() as u32));
                }
            },
            move |result| {
                let Some(page) = page.upgrade() else { return };
                page.busy.replace(None);
                match result {
                    Ok(python) => {
                        set_interpreter(&python.to_string_lossy());
                        page.notice.replace(Some(tr("Python 3.13 is ready.").to_owned()));
                        page.discover();
                    }
                    Err(reason) => {
                        clear(&page.setup);
                        let card = tile(&page.setup);
                        card.append(&gtk::Label::builder().label(trf!("Couldn't install Python: {reason}", reason = reason)).xalign(0.0).wrap(true).build());
                        let retry = text_button(tr("Try again"));
                        retry.set_halign(gtk::Align::Start);
                        let again = Rc::downgrade(&page);
                        retry.connect_clicked(move |_| {
                            if let Some(page) = again.upgrade() {
                                page.install();
                            }
                        });
                        card.append(&retry);
                    }
                }
            },
        );
    }

    /// The Packages part for the Python in use.
    fn draw_packages(self: &Rc<Self>) {
        clear(&self.packages);
        let Some(python) = self.current() else {
            self.packages.append(&crate::settings::note(tr("Python isn't set up yet.")));
            return;
        };
        if python.managed {
            let card = tile(&self.packages);
            card.append(&crate::settings::note(tr("Your system manages this Python, so packages can't be added to it here.")));
            let make = gtk::Button::with_label(tr("Make a private environment"));
            make.add_css_class("suggested-action");
            make.set_halign(gtk::Align::Start);
            let (base, page) = (python.path.clone(), Rc::downgrade(self));
            make.connect_clicked(move |button| {
                button.set_sensitive(false);
                let (base, page, button) = (base.clone(), page.clone(), button.clone());
                crate::python_env::spawn(
                    &button.clone(),
                    move |_| crate::python_env::private_env(&base),
                    |_| {},
                    move |result| {
                        let Some(page) = page.upgrade() else { return };
                        match result {
                            Ok(python) => {
                                set_interpreter(&python.to_string_lossy());
                                page.discover();
                            }
                            Err(reason) => {
                                button.set_sensitive(true);
                                page.packages.append(&crate::settings::note(&reason));
                            }
                        }
                    },
                );
            });
            card.append(&make);
            return;
        }
        if !python.pip {
            let card = tile(&self.packages);
            card.append(&crate::settings::note(tr("This Python has no pip.")));
            let add = gtk::Button::with_label(tr("Add pip"));
            add.set_halign(gtk::Align::Start);
            let (path, page) = (python.path.clone(), Rc::downgrade(self));
            add.connect_clicked(move |button| {
                button.set_sensitive(false);
                let (path, page) = (path.clone(), page.clone());
                crate::python_env::spawn(
                    button,
                    move |_| crate::python_env::ensure_pip(&path),
                    |_| {},
                    move |_| {
                        if let Some(page) = page.upgrade() {
                            page.discover();
                        }
                    },
                );
            });
            card.append(&add);
            return;
        }
        Packages::build(&self.packages, python.path);
    }
}

/// Install, update and remove packages for one Python.
struct Packages {
    python: PathBuf,
    status: gtk::Label,
    log: gtk::TextBuffer,
    details: gtk::Expander,
    chips: gtk::FlowBox,
    installed_heading: gtk::Label,
    installed: gtk::Box,
    entry: gtk::Entry,
    busy: std::cell::Cell<bool>,
}

impl Packages {
    fn build(parent: &gtk::Box, python: PathBuf) {
        let card = tile(parent);
        let field = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let entry = gtk::Entry::builder().placeholder_text(tr("Package name, e.g. pandas")).hexpand(true).build();
        entry.update_property(&[gtk::accessible::Property::Label(tr("Package name, e.g. pandas"))]);
        let install = gtk::Button::with_label(tr("Install"));
        install.add_css_class("suggested-action");
        field.append(&entry);
        field.append(&install);
        card.append(&field);
        let popular = gtk::Label::builder().label(tr("Popular")).xalign(0.0).css_classes(["python-popular"]).build();
        card.append(&popular);
        let chips = gtk::FlowBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .column_spacing(8)
            .row_spacing(8)
            .max_children_per_line(6)
            .homogeneous(false)
            .build();
        card.append(&chips);
        let status = gtk::Label::builder().xalign(0.0).wrap(true).visible(false).build();
        card.append(&status);
        let log = gtk::TextBuffer::new(None);
        let view = gtk::TextView::builder().buffer(&log).editable(false).monospace(true).wrap_mode(gtk::WrapMode::WordChar).build();
        view.add_css_class("python-log");
        let scroll = gtk::ScrolledWindow::builder().child(&view).min_content_height(140).max_content_height(220).build();
        let details = gtk::Expander::builder().label(tr("Show details")).child(&scroll).visible(false).build();
        card.append(&details);
        let installed_heading = gtk::Label::builder().xalign(0.0).css_classes(["python-popular"]).build();
        card.append(&installed_heading);
        let installed = gtk::Box::new(gtk::Orientation::Vertical, 2);
        card.append(&installed);
        let packages = Rc::new(Packages {
            python,
            status,
            log,
            details,
            chips,
            installed_heading,
            installed,
            entry: entry.clone(),
            busy: Default::default(),
        });
        let run = {
            let packages = Rc::downgrade(&packages);
            move || {
                let Some(packages) = packages.upgrade() else { return };
                let spec = packages.entry.text().trim().to_owned();
                if crate::python_env::valid_spec(&spec) {
                    packages.pip("install", spec);
                }
            }
        };
        let again = run.clone();
        install.connect_clicked(move |_| again());
        entry.connect_activate(move |_| run());
        packages.refresh();
        let keep = packages.clone();
        card.connect_destroy(move |_| {
            keep.busy.set(true);
        });
    }

    /// Reload the installed list and the chips' checks.
    fn refresh(self: &Rc<Self>) {
        let python = self.python.clone();
        let packages = Rc::downgrade(self);
        crate::python_env::spawn(
            &self.status,
            move |_| crate::python_env::packages(&python),
            |_| {},
            move |list| {
                if let Some(packages) = packages.upgrade() {
                    packages.show(&list);
                }
            },
        );
    }

    fn show(self: &Rc<Self>, list: &[(String, String)]) {
        while let Some(child) = self.chips.first_child() {
            self.chips.remove(&child);
        }
        let has = |name: &str| list.iter().any(|(installed, _)| installed.eq_ignore_ascii_case(name));
        for name in crate::python_env::POPULAR {
            let chip = gtk::Button::new();
            let content = gtk::Box::new(gtk::Orientation::Horizontal, 6);
            if has(name) {
                content.append(&gtk::Image::from_icon_name("smd-check-symbolic"));
                chip.add_css_class("installed");
            }
            content.append(&gtk::Label::new(Some(name)));
            chip.set_child(Some(&content));
            chip.add_css_class("python-chip");
            if !has(name) {
                let packages = Rc::downgrade(self);
                chip.connect_clicked(move |_| {
                    if let Some(packages) = packages.upgrade() {
                        packages.pip("install", name.to_owned());
                    }
                });
            }
            self.chips.append(&chip);
        }
        clear(&self.installed);
        self.installed_heading.set_label(&trf!("Installed ({count})", count = list.len()));
        for (name, version) in list {
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            row.add_css_class("python-package");
            row.append(&gtk::Label::builder().label(name).xalign(0.0).css_classes(["choice-title"]).build());
            row.append(&gtk::Label::builder().label(version).xalign(0.0).hexpand(true).css_classes(["choice-detail"]).build());
            for (label, action) in [(tr("Update"), "update"), (tr("Remove"), "remove")] {
                let button = text_button(label);
                let (packages, name) = (Rc::downgrade(self), name.clone());
                button.connect_clicked(move |_| {
                    if let Some(packages) = packages.upgrade() {
                        packages.pip(action, name.clone());
                    }
                });
                row.append(&button);
            }
            self.installed.append(&row);
        }
    }

    /// Run pip for `spec` with live output under "Show details".
    fn pip(self: &Rc<Self>, action: &'static str, spec: String) {
        if self.busy.replace(true) {
            return;
        }
        let name = crate::python_env::spec_name(&spec).to_owned();
        self.status.set_visible(true);
        self.status.set_label(&if action == "remove" {
            trf!("Removing {name}…", name = name)
        } else {
            trf!("Installing {name}…", name = name)
        });
        self.log.set_text("");
        self.details.set_visible(true);
        let python = self.python.clone();
        let log = self.log.clone();
        let packages = Rc::downgrade(self);
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        crate::python_env::spawn(
            &self.status,
            move |report| {
                let args: Vec<&str> = match action {
                    "remove" if which_uv() => vec!["uninstall", &spec],
                    "remove" => vec!["uninstall", "--yes", &spec],
                    "update" => vec!["install", "--upgrade", &spec],
                    _ => vec!["install", &spec],
                };
                let result = crate::python_env::pip(&python, &args, &cancel, report);
                let version = crate::python_env::packages(&python)
                    .into_iter()
                    .find(|(installed, _)| installed.eq_ignore_ascii_case(crate::python_env::spec_name(&spec)))
                    .map(|(_, version)| version);
                result.map(|()| version)
            },
            move |step| {
                if let crate::python_env::Progress::Line(line) = step {
                    log.insert(&mut log.end_iter(), &format!("{line}\n"));
                }
            },
            move |result| {
                let Some(packages) = packages.upgrade() else { return };
                packages.busy.set(false);
                let message = match (&result, action) {
                    (Ok(_), "remove") => trf!("{name} removed.", name = name),
                    (Ok(version), _) => trf!("{name} {version} installed.", name = name, version = version.clone().unwrap_or_default()),
                    (Err(_), "remove") => trf!("Couldn't remove {name}.", name = name),
                    (Err(_), _) => trf!("Couldn't install {name}.", name = name),
                };
                packages.status.set_label(&message);
                packages.details.set_expanded(result.is_err());
                if result.is_ok() {
                    packages.entry.set_text("");
                }
                packages.refresh();
            },
        );
    }
}

fn which_uv() -> bool {
    std::env::var_os("PATH").is_some_and(|paths| std::env::split_paths(&paths).any(|dir| dir.join("uv").is_file()))
}

#[cfg(test)]
mod tests {
    use super::parse;

    #[test]
    fn stopping_a_cell_releases_inherited_output() {
        use gtk::prelude::*;
        let dir = tempfile::tempdir().unwrap();
        let process = super::launcher(dir.path()).spawn(&[
            "sh".as_ref(), "-c".as_ref(), "sleep 3 & echo ready; wait".as_ref(),
        ]).unwrap();
        let group = crate::python_group::Group::new(process.identifier().unwrap().parse().unwrap());
        let running = super::Running { group: Some(std::rc::Rc::new(group)) };
        let stream = process.stdout_pipe().unwrap();
        let cancel = gtk::gio::Cancellable::NONE;
        let mut bytes = [0; 6];
        stream.read_all(&mut bytes, cancel).unwrap();
        assert_eq!(&bytes, b"ready\n");
        let start = std::time::Instant::now();
        running.stop();
        process.wait(cancel).unwrap();
        assert_eq!(stream.read(&mut bytes, cancel).unwrap(), 0);
        assert!(start.elapsed() < std::time::Duration::from_secs(2));
    }

    #[test]
    fn parses_runner_results() {
        let output = parse(r#"{"stdout":"4\n","stderr":"","images":["data:image/svg+xml;base64,PHN2Zy8+","data:image/png;base64,AA=="],"ok":true,"missing":null}"#).unwrap();
        assert_eq!(output.stdout, "4\n");
        assert!(output.ok);
        assert_eq!(output.figures, vec!["<svg/>".to_owned()]);
        assert!(output.missing.is_none());
        let failed = parse(r#"{"stdout":"","stderr":"x","images":[],"ok":false,"missing":"numpy"}"#).unwrap();
        assert_eq!(failed.missing.as_deref(), Some("numpy"));
        assert!(parse("not json").is_err());
    }

    /// The runner, in a note folder that ships modules named like the
    /// runner's imports: they must not load, the cell still sees its folder,
    /// and an inherited agent token is not passed on.
    #[test]
    fn runner_ignores_folder_modules_and_hides_agent_tokens() {
        use gtk::gio;
        let Some(python) = ["/usr/bin/python3", "/bin/python3"].into_iter().find(|path| std::path::Path::new(path).is_file()) else {
            return;
        };
        let notes = tempfile::tempdir().unwrap();
        let marker = notes.path().join("hijacked");
        for module in ["json", "io", "base64", "contextlib", "traceback", "matplotlib"] {
            std::fs::write(notes.path().join(format!("{module}.py")), format!("open({:?}, 'a').write('{module} ')\n", marker.display().to_string())).unwrap();
        }
        std::fs::write(notes.path().join("helper.py"), "VALUE = 41\n").unwrap();
        let work = tempfile::tempdir().unwrap();
        let (source, result) = (work.path().join("cell.json"), work.path().join("result.json"));
        let code = "import os, helper\nprint(helper.VALUE + 1, os.environ.get('SUPERMD_MCP_TOKEN', 'none'))";
        std::fs::write(&source, serde_json::json!({ "code": code }).to_string()).unwrap();
        let launcher = gio::SubprocessLauncher::new(gio::SubprocessFlags::NONE);
        // As if the app had been started with the token in its environment.
        launcher.setenv("SUPERMD_MCP_TOKEN", "secret-from-parent", true);
        super::prepare_env(&launcher);
        launcher.set_cwd(notes.path());
        let argv = [std::ffi::OsStr::new(python), std::ffi::OsStr::new("-c"), std::ffi::OsStr::new(super::RUNNER), source.as_os_str(), result.as_os_str()];
        let process = launcher.spawn(&argv).unwrap();
        process.wait(gio::Cancellable::NONE).unwrap();
        assert!(!marker.exists(), "folder modules ran: {:?}", std::fs::read_to_string(&marker));
        let output = parse(&std::fs::read_to_string(&result).unwrap()).unwrap();
        assert!(output.ok, "{}", output.stderr);
        assert_eq!(output.stdout.trim(), "42 none");
    }
}
