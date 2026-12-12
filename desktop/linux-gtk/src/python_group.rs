//! Each cell and setup command owns a fresh process group. Reap the leader
//! separately from draining pipes: its children may still have copies open.
use std::collections::HashSet;
use std::sync::{LazyLock, Mutex};
use std::sync::atomic::{AtomicBool, Ordering};

static GROUPS: LazyLock<Mutex<HashSet<i32>>> = LazyLock::new(Default::default);
static CLOSING: AtomicBool = AtomicBool::new(false);

pub(super) struct Group(i32, AtomicBool);

impl Group {
    pub fn new(pid: u32) -> Self {
        let pid = i32::try_from(pid).unwrap();
        assert!(pid > 1);
        let mut active = GROUPS.lock().unwrap();
        let closing = CLOSING.load(Ordering::Acquire);
        if closing {
            terminate(pid);
        } else {
            active.insert(pid);
        }
        Self(pid, AtomicBool::new(!closing))
    }

    pub fn stop(&self) {
        let mut active = GROUPS.lock().unwrap();
        if self.1.swap(false, Ordering::Relaxed) && active.remove(&self.0) {
            terminate(self.0);
        }
    }
}

impl Drop for Group {
    fn drop(&mut self) {
        self.stop();
    }
}

fn terminate(pid: i32) {
    // Only leaders spawned with setpgid(0, 0) are registered. Negative
    // pid targets that private group, never the editor's process group.
    unsafe { libc::kill(-pid, libc::SIGKILL); }
}

pub(super) fn shutdown() {
    CLOSING.store(true, Ordering::Release);
    for pid in GROUPS.lock().unwrap().drain() {
        terminate(pid);
    }
}
