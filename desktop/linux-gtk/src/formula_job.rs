//! Typesetting formulas with the engine, one bounded queue for the whole app.
//!
//! Every reader, Live editor and table asks for its formulas here. At most
//! [`RUNNING`] engine processes run at once and the job whose widget is on
//! screen goes first, so a restored session of many tabs typesets the visible
//! tab first and the others when they are shown, instead of starting a dozen
//! engines together that starve each other into the watchdog. A failed job
//! reports `None`: callers keep its formulas pending and ask again.

use gtk::{gio, glib, prelude::*};
use smd_document::{FormulaImage, MathSnippet};
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    ffi::OsStr,
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};

/// Engines running at once.
const RUNNING: usize = 2;
/// Jobs waiting at once; past this the oldest off-screen job is turned back
/// (its owner keeps the formulas pending and asks again when shown).
const WAITING: usize = 24;
/// One engine run, counted from its start rather than from the request.
const WATCHDOG: Duration = Duration::from_secs(15);

pub(super) type Images = Option<Vec<Option<FormulaImage>>>;

#[derive(Default)]
struct State {
    process: RefCell<Option<gio::Subprocess>>,
    cancelled: Cell<bool>,
}

/// A queued or running typesetting job; cancel it when its owner goes away.
pub(super) struct Job(Rc<State>);

impl Job {
    pub(super) fn cancel(&self) {
        self.0.cancelled.set(true);
        if let Some(process) = self.0.process.take() {
            process.force_exit();
        }
    }
}

struct Waiting {
    engine: PathBuf,
    command: &'static str,
    input: String,
    owner: glib::WeakRef<gtk::Widget>,
    completed: Box<dyn FnOnce(Images)>,
    state: Rc<State>,
}

impl Waiting {
    fn on_screen(&self) -> bool {
        self.owner.upgrade().is_some_and(|owner| owner.is_mapped())
    }
}

thread_local! {
    static QUEUE: RefCell<VecDeque<Waiting>> = const { RefCell::new(VecDeque::new()) };
    static ACTIVE: Cell<usize> = const { Cell::new(0) };
    /// The running jobs' owners, to stop a job whose owner has gone.
    static RUNNING_OWNERS: RefCell<Vec<(glib::WeakRef<gtk::Widget>, Rc<State>)>> = const { RefCell::new(Vec::new()) };
}

/// Jobs waiting and engines running, for tests.
#[cfg(test)]
pub(super) fn load() -> (usize, usize) {
    (QUEUE.with(|queue| queue.borrow().len()), ACTIVE.get())
}

/// Drop work nobody will see: a queued job whose owner is gone completes
/// with `None` (at idle, never re-entering its caller); a running one is
/// stopped, freeing its engine for the jobs behind it.
fn drop_orphans() {
    let orphans: Vec<Waiting> = QUEUE.with(|queue| {
        let mut queue = queue.borrow_mut();
        let (orphans, kept): (VecDeque<_>, VecDeque<_>) =
            queue.drain(..).partition(|job| job.owner.upgrade().is_none());
        *queue = kept;
        orphans.into_iter().collect()
    });
    for job in orphans {
        glib::idle_add_local_once(move || {
            if !job.state.cancelled.get() {
                (job.completed)(None);
            }
        });
    }
    RUNNING_OWNERS.with(|running| {
        running.borrow_mut().retain(|(owner, state)| {
            if state.process.borrow().is_none() {
                return false;
            }
            if owner.upgrade().is_none() {
                state.cancelled.set(true);
                if let Some(process) = state.process.borrow().as_ref() {
                    process.force_exit();
                }
                return false;
            }
            true
        });
    });
}

/// Queue `formulas` for `owner`; `completed` runs once with the images, or
/// `None` if the engine failed, timed out or the job was turned back.
pub(super) fn start(
    engine: &Path,
    formulas: &[MathSnippet],
    owner: &impl IsA<gtk::Widget>,
    completed: impl FnOnce(Images) + 'static,
) -> Job {
    let Ok(input) = serde_json::to_string(formulas) else {
        glib::idle_add_local_once(move || completed(None));
        return Job(Rc::new(State::default()));
    };
    start_command(engine, "formula-images-partial-json", input, owner, completed)
}

/// Queue an engine `command` reading `input` on stdin and answering with
/// formula images, as [`start`] does.
pub(super) fn start_command(
    engine: &Path,
    command: &'static str,
    input: String,
    owner: &impl IsA<gtk::Widget>,
    completed: impl FnOnce(Images) + 'static,
) -> Job {
    let state = Rc::new(State::default());
    let turned_back = QUEUE.with(|queue| {
        let mut queue = queue.borrow_mut();
        queue.push_back(Waiting {
            engine: engine.to_owned(),
            command,
            input,
            owner: owner.upcast_ref::<gtk::Widget>().downgrade(),
            completed: Box::new(completed),
            state: state.clone(),
        });
        queue.retain(|job| !job.state.cancelled.get());
        let mut turned_back = Vec::new();
        while queue.len() > WAITING {
            let flags: Vec<bool> = queue.iter().map(Waiting::on_screen).collect();
            let index = evict(&flags);
            turned_back.extend(queue.remove(index));
        }
        turned_back
    });
    for job in turned_back {
        // Never re-enter the caller, which stores its `Job` after this returns.
        glib::idle_add_local_once(move || {
            if !job.state.cancelled.get() {
                (job.completed)(None);
            }
        });
    }
    pump();
    Job(state)
}

/// The job to run next: the first one on screen, else the oldest.
fn next(on_screen: &[bool]) -> Option<usize> {
    on_screen
        .iter()
        .position(|shown| *shown)
        .or((!on_screen.is_empty()).then_some(0))
}

/// The job to turn back when the queue is full: the oldest off screen, else the oldest.
fn evict(on_screen: &[bool]) -> usize {
    on_screen.iter().position(|shown| !shown).unwrap_or(0)
}

fn pump() {
    drop_orphans();
    while ACTIVE.get() < RUNNING {
        let job = QUEUE.with(|queue| {
            let mut queue = queue.borrow_mut();
            queue.retain(|job| !job.state.cancelled.get());
            let flags: Vec<bool> = queue.iter().map(Waiting::on_screen).collect();
            next(&flags).and_then(|index| queue.remove(index))
        });
        let Some(job) = job else {
            return;
        };
        run(job);
    }
}

fn run(job: Waiting) {
    let Waiting {
        engine,
        command,
        input,
        owner,
        completed,
        state,
    } = job;
    let worker = gio::Subprocess::newv(
        &[engine.as_os_str(), OsStr::new(command)],
        gio::SubprocessFlags::STDIN_PIPE
            | gio::SubprocessFlags::STDOUT_PIPE
            | gio::SubprocessFlags::STDERR_SILENCE,
    );
    let Ok(worker) = worker else {
        glib::idle_add_local_once(move || completed(None));
        return;
    };
    ACTIVE.set(ACTIVE.get() + 1);
    state.process.replace(Some(worker.clone()));
    RUNNING_OWNERS.with(|running| running.borrow_mut().push((owner, state.clone())));
    let watchdog = worker.downgrade();
    let timeout = glib::timeout_add_local_once(WATCHDOG, move || {
        if let Some(worker) = watchdog.upgrade() {
            worker.force_exit();
        }
    });
    let process = worker.clone();
    worker.communicate_utf8_async(Some(input), gio::Cancellable::NONE, move |result| {
        if let Some(source) = glib::MainContext::default().find_source_by_id(&timeout) {
            source.destroy();
        }
        ACTIVE.set(ACTIVE.get().saturating_sub(1));
        state.process.take();
        if !state.cancelled.get() {
            let images = process.is_successful().then_some(()).and_then(|_| {
                let (output, _) = result.ok()?;
                serde_json::from_str(output.as_deref()?).ok()
            });
            completed(images);
        }
        pump();
    });
}

/// Delay before asking again after `failures` failed jobs in a row.
pub(super) fn backoff(failures: u32) -> Duration {
    Duration::from_millis(400 << failures.min(4).saturating_sub(1)).min(Duration::from_secs(5))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_visible_tab_typesets_first_and_background_tabs_wait() {
        assert_eq!(next(&[]), None);
        assert_eq!(next(&[false, false, true, false]), Some(2));
        assert_eq!(next(&[false, false]), Some(0));
        assert_eq!(evict(&[true, false, false]), 1);
        assert_eq!(evict(&[true, true]), 0);
    }

    #[test]
    fn failed_jobs_back_off_but_keep_retrying() {
        assert_eq!(backoff(1), Duration::from_millis(400));
        assert_eq!(backoff(2), Duration::from_millis(800));
        assert_eq!(backoff(4), Duration::from_millis(3200));
        assert_eq!(backoff(40), Duration::from_millis(3200));
    }
}
