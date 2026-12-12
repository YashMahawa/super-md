//! Timings for the real-machine probe (`--perf`): how long the main thread
//! spends in each handler, collected while `REZE_PERF` is set and printed as
//! `reze-perf` lines. Off, every call is one flag check.

use std::cell::{Cell, RefCell};
use std::time::Instant;

thread_local! {
    static ON: Cell<Option<bool>> = const { Cell::new(None) };
    static SAMPLES: RefCell<Vec<(&'static str, f64)>> = const { RefCell::new(Vec::new()) };
}

pub fn on() -> bool {
    ON.with(|on| *on.get().get_or_insert_with(|| std::env::var_os("REZE_PERF").is_some()))
}

/// Times its scope as `label` (when on).
pub struct Span(Option<(&'static str, Instant)>);

pub fn span(label: &'static str) -> Span {
    Span(on().then(|| (label, Instant::now())))
}

impl Drop for Span {
    fn drop(&mut self) {
        if let Some((label, start)) = self.0.take() {
            record(label, start.elapsed().as_secs_f64() * 1000.0);
        }
    }
}

pub fn record(label: &'static str, ms: f64) {
    if on() {
        // A long step shows at once, even if its phase never ends.
        if ms >= 200.0 {
            eprintln!("reze-perf slow {label} ms={ms:.0}");
        }
        SAMPLES.with(|samples| samples.borrow_mut().push((label, ms)));
    }
}

/// Every span since the last call, as `label:count:p50:max` (milliseconds).
pub fn take_summary() -> String {
    let samples = SAMPLES.with(|samples| std::mem::take(&mut *samples.borrow_mut()));
    summary(&samples)
}

pub fn summary(samples: &[(&'static str, f64)]) -> String {
    let mut labels: Vec<&str> = samples.iter().map(|(label, _)| *label).collect();
    labels.sort_unstable();
    labels.dedup();
    labels
        .iter()
        .map(|label| {
            let mut times: Vec<f64> = samples.iter().filter(|(l, _)| l == label).map(|(_, ms)| *ms).collect();
            times.sort_by(f64::total_cmp);
            let p50 = times[(times.len() - 1) / 2];
            let max = times[times.len() - 1];
            format!("{label}:{}:{p50:.1}:{max:.1}", times.len())
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    #[test]
    fn summary_gives_count_median_and_worst() {
        let samples = [("type", 3.0), ("type", 1.0), ("type", 9.0), ("render", 40.0)];
        assert_eq!(super::summary(&samples), "render:1:40.0:40.0 type:3:3.0:9.0");
        assert_eq!(super::summary(&[]), "");
    }
}
