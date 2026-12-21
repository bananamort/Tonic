//! Log-only startup-freeze (#92) observability for the headless runtime.
//!
//! Polls the same engine log directory as `game_log` and prints one warning
//! when Cordial's startup-finalize freeze shape is detected. It never stops or
//! restarts the engine process itself; recovery lives in `tonic-supervisor`.

use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};
use tonic_core::freeze_recovery::{Verdict, Watcher, FROZEN_AFTER};

const POLL_INTERVAL: Duration = Duration::from_secs(1);

static STARTED: OnceLock<SystemTime> = OnceLock::new();

/// Record when this launch began so earlier logs in the profile are ignored.
pub fn note_start() {
    let _ = STARTED.set(SystemTime::now());
}

fn started_at() -> SystemTime {
    *STARTED.get_or_init(SystemTime::now)
}

fn logs_dir() -> PathBuf {
    crate::profile::engine_data().join("files/appData/logs")
}

struct State {
    watcher: Watcher,
    last_poll: Option<Instant>,
    finished: bool,
}

/// Poll at most once per second. Called from the looper housekeeping loop
/// alongside `game_log::poll`.
pub fn poll() {
    static STATE: Mutex<Option<State>> = Mutex::new(None);
    let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    if guard.as_ref().is_some_and(|state| state.finished) {
        return;
    }
    let now = Instant::now();
    let state = guard.get_or_insert_with(|| State {
        watcher: Watcher::since(logs_dir(), started_at()),
        last_poll: None,
        finished: false,
    });
    if state
        .last_poll
        .is_some_and(|last| now.duration_since(last) < POLL_INTERVAL)
    {
        return;
    }
    state.last_poll = Some(now);
    if state.watcher.timed_out() {
        state.finished = true;
        return;
    }
    match state.watcher.poll() {
        Verdict::Undecided => {}
        Verdict::Healthy => state.finished = true,
        Verdict::Frozen => {
            println!(
                "[engine] warning: startup finalize freeze detected (#92); no ~UgcExperienceController after {}s",
                FROZEN_AFTER.as_secs()
            );
            state.finished = true;
        }
    }
}
