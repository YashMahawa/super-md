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
import sys, json, io, base64, contextlib, traceback
source_path, result_path = sys.argv[-2], sys.argv[-1]
with open(source_path, encoding="utf-8") as handle:
    payload = json.load(handle)
out = io.StringIO(); err = io.StringIO(); images = []; ok = True; plt = None
try:
    try:
        import matplotlib
        matplotlib.use("Agg")
        import matplotlib.pyplot as plt
    except ImportError:
        plt = None
    with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
        exec(compile(payload["code"], "<Super MD cell>", "exec"), {"__name__": "__main__"})
    if plt is not None:
        for number in plt.get_fignums()[:16]:
            data = io.BytesIO()
            plt.figure(number).savefig(data, format="svg", bbox_inches="tight")
            if data.tell() <= 8000000:
                images.append("data:image/svg+xml;base64," + base64.b64encode(data.getvalue()).decode())
except BaseException as error:
    ok = False
    frames = [frame for frame in traceback.extract_tb(error.__traceback__) if frame.filename == "<Super MD cell>"]
    lines = payload["code"].splitlines()
    for frame in frames:
        text = lines[frame.lineno - 1].strip() if frame.lineno and frame.lineno <= len(lines) else ""
        err.write(f"Line {frame.lineno}" + (f": {text}" if text else "") + "\n")
    if isinstance(error, ModuleNotFoundError) and error.name in ("matplotlib", "numpy"):
        err.write(f"{error.name} is not installed for this Python. Choose another interpreter in Settings > Python.\n")
    else:
        err.write("".join(traceback.format_exception_only(type(error), error)))
finally:
    if plt is not None:
        try: plt.close("all")
        except Exception: pass
with open(result_path, "w", encoding="utf-8") as handle:
    json.dump({"stdout": out.getvalue()[:200000], "stderr": err.getvalue()[:200000], "images": images, "ok": ok}, handle)
"#;

const PROBE: &str = "import sys,json,importlib.util as u;print(json.dumps({'version':'%d.%d.%d'%sys.version_info[:3],\
'venv':sys.prefix!=getattr(sys,'base_prefix',sys.prefix),\
'matplotlib':u.find_spec('matplotlib') is not None,'numpy':u.find_spec('numpy') is not None}))";

pub(super) struct Output {
    pub stdout: String,
    pub stderr: String,
    /// SVG documents, one per figure.
    pub figures: Vec<String>,
    pub ok: bool,
}

/// The interpreter cells run with: Settings > Python, else `python3`.
pub(super) fn interpreter() -> String {
    let file = glib::KeyFile::new();
    let _ = file.load_from_file(crate::fonts::settings_path(), glib::KeyFileFlags::NONE);
    file.string("Python", "Interpreter")
        .map(|value| value.to_string())
        .ok()
        .filter(|value| !value.trim().is_empty())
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
    for key in ["PYTHONHOME", "PYTHONPATH", "PYTHONSTARTUP", "PYTHONINSPECT"] {
        launcher.unsetenv(key);
    }
    launcher.setenv("PYTHONIOENCODING", "utf-8", true);
    launcher.setenv("MPLBACKEND", "Agg", true);
    launcher.set_cwd(cwd);
    launcher
}

/// A running cell; `stop` ends it early.
pub(super) struct Running {
    process: gio::Subprocess,
}

impl Running {
    pub(super) fn stop(&self) {
        self.process.force_exit();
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
            done(Err(trf!(
                "Could not start {executable}: {error}. Choose an interpreter in Settings › Python.",
                executable = executable,
                error = error.message()
            )));
            return None;
        }
    };
    let timer = {
        let process = process.clone();
        glib::timeout_add_local_once(TIMEOUT, move || process.force_exit())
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
            let reason = &reason[reason.len().saturating_sub(2000)..];
            done(Err(if reason.is_empty() { tr("Python exited without a result.").to_owned() } else { reason.to_owned() }));
            return;
        };
        done(parse(&text));
    });
    Some(Running { process })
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
        }
        Ok(output) => {
            area.remove_css_class("failed");
            if !output.ok {
                area.add_css_class("failed");
            }
            if !output.stdout.is_empty() {
                area.append(&text(&output.stdout, false));
            }
            if !output.stderr.is_empty() {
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

/// Settings > Python: choose the interpreter cells run with.
pub(super) fn settings_page() -> gtk::Widget {
    let section = crate::settings::section();
    section.append(&crate::settings::heading(tr("Python")));
    section.append(&crate::settings::note(tr(
        "Python cells run only when you press Run, locally with the interpreter chosen here. Matplotlib figures appear under the cell.",
    )));
    let list = crate::settings::card();
    section.append(&list);
    let current = interpreter();
    let mut group: Option<gtk::ToggleButton> = None;
    let mut found = candidates();
    if !found.iter().any(|path| path.to_string_lossy() == current) {
        found.insert(0, PathBuf::from(&current));
    }
    list.set_spacing(4);
    for path in found {
        let shown = path.to_string_lossy().into_owned();
        // One selectable card per interpreter: path and what it can run,
        // with a check on the chosen one (an M3 list item, not a radio).
        let content = gtk::Box::new(gtk::Orientation::Horizontal, 14);
        let words = gtk::Box::new(gtk::Orientation::Vertical, 2);
        words.set_hexpand(true);
        let title = gtk::Label::builder().label(&shown).xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::Middle).build();
        title.add_css_class("choice-title");
        let detail = gtk::Label::builder().label(tr("Checking…")).xalign(0.0).wrap(true).build();
        detail.add_css_class("choice-detail");
        words.append(&title);
        words.append(&detail);
        let mark = gtk::Image::from_icon_name("object-select-symbolic");
        mark.add_css_class("choice-mark");
        content.append(&words);
        content.append(&mark);
        let choice = gtk::ToggleButton::builder().child(&content).build();
        choice.add_css_class("choice-row");
        choice.set_group(group.as_ref());
        group.get_or_insert_with(|| choice.clone());
        choice.set_active(shown == current);
        choice.update_property(&[gtk::accessible::Property::Label(&trf!("Python interpreter {path}", path = shown))]);
        list.append(&choice);
        let chosen = shown.clone();
        choice.connect_toggled(move |choice| {
            if choice.is_active() {
                set_interpreter(&chosen);
            }
        });
        probe(&shown, move |summary| detail.set_label(&summary));
    }
    section.append(&crate::settings::heading(tr("Custom interpreter path")));
    let custom = gtk::Entry::builder()
        .placeholder_text("/path/to/venv/bin/python")
        .text(if current.contains('/') { current.as_str() } else { "" })
        .build();
    custom.update_property(&[gtk::accessible::Property::Label(tr("Custom interpreter path"))]);
    let status_label = crate::settings::note(tr("Press Enter to use this interpreter."));
    let status = status_label.clone();
    custom.connect_activate(move |entry| {
        let path = entry.text().trim().to_owned();
        if path.is_empty() {
            return;
        }
        set_interpreter(&path);
        let status = status.clone();
        status.set_label(tr("Checking…"));
        probe(&path, move |summary| status.set_label(&trf!("In use · {summary}", summary = summary)));
    });
    section.append(&custom);
    section.append(&status_label);
    section.append(&crate::settings::note(tr("Local Python is not sandboxed. Only run cells from notes you trust.")));
    section.upcast()
}

/// Interpreters on PATH and in the usual virtual-environment folders.
fn candidates() -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = Vec::new();
    let mut add = |path: PathBuf| {
        let Ok(real) = std::fs::canonicalize(&path) else { return };
        if !path.is_file() || found.iter().any(|known| std::fs::canonicalize(known).ok().as_ref() == Some(&real)) {
            return;
        }
        found.push(path);
    };
    let names = |name: &str| {
        name == "python3" || name == "python" || name.strip_prefix("python3.").is_some_and(|minor| minor.chars().all(|c| c.is_ascii_digit()))
    };
    if let Some(paths) = std::env::var_os("PATH") {
        for folder in std::env::split_paths(&paths) {
            let Ok(entries) = std::fs::read_dir(&folder) else { continue };
            let mut local: Vec<PathBuf> = entries
                .flatten()
                .filter(|entry| entry.file_name().to_str().is_some_and(names))
                .map(|entry| entry.path())
                .collect();
            local.sort();
            for path in local {
                add(path);
            }
        }
    }
    let home = glib::home_dir();
    for venv in [".venv", "venv", ".local/share/super-md/python"] {
        add(home.join(venv).join("bin/python3"));
    }
    found
}

fn probe(executable: &str, report: impl FnOnce(String) + 'static) {
    let cwd = glib::tmp_dir();
    let argv = [std::ffi::OsStr::new(executable), std::ffi::OsStr::new("-c"), std::ffi::OsStr::new(PROBE)];
    let Ok(process) = launcher(&cwd).spawn(&argv) else {
        report(tr("Not runnable").to_owned());
        return;
    };
    let timer = {
        let process = process.clone();
        glib::timeout_add_local_once(Duration::from_secs(6), move || process.force_exit())
    };
    let timer = RefCell::new(Some(timer));
    process.communicate_utf8_async(None, gio::Cancellable::NONE, move |outcome| {
        if let Some(timer) = timer.borrow_mut().take() {
            if glib::MainContext::default().find_source_by_id(&timer).is_some() {
                timer.remove();
            }
        }
        let summary = outcome
            .ok()
            .and_then(|(stdout, _)| stdout)
            .and_then(|text| serde_json::from_str::<serde_json::Value>(text.as_str()).ok())
            .map(|info| {
                let flag = |name: &str| info.get(name).and_then(|value| value.as_bool()).unwrap_or(false);
                let mut parts = vec![format!("Python {}", info.get("version").and_then(|v| v.as_str()).unwrap_or("?"))];
                if flag("venv") {
                    parts.push(tr("virtual environment").to_owned());
                }
                parts.push(if flag("matplotlib") { "Matplotlib".to_owned() } else { tr("no Matplotlib").to_owned() });
                parts.push(if flag("numpy") { "NumPy".to_owned() } else { tr("no NumPy").to_owned() });
                parts.join(" · ")
            })
            .unwrap_or_else(|| tr("Not runnable").to_owned());
        report(summary);
    });
}

#[cfg(test)]
mod tests {
    use super::parse;

    #[test]
    fn parses_runner_results() {
        let output = parse(r#"{"stdout":"4\n","stderr":"","images":["data:image/svg+xml;base64,PHN2Zy8+","data:image/png;base64,AA=="],"ok":true}"#).unwrap();
        assert_eq!(output.stdout, "4\n");
        assert!(output.ok);
        assert_eq!(output.figures, vec!["<svg/>".to_owned()]);
        assert!(parse("not json").is_err());
    }
}
