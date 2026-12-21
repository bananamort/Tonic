//! Recognising the signed-in startup freeze (#92) from the engine's own log,
//! and deciding how many times to restart it.
//!
//! Adapted from Cordial's `crates/cordial-shell/src/freeze_recovery.rs`
//! (GPL-3.0-or-later). The freeze is a client that starts, logs
//! `Forcing finalize`, and then waits for a task nothing posts. It prints
//! nothing further, burns little CPU and does not exit, so supervision that
//! only waits for a process to die waits forever. Healthy runs log a
//! `RenderView destroyed[...]` prefix before the first `Forcing finalize` and
//! `~UgcExperienceController` afterwards; frozen runs never log the render
//! view release and do not log the destructor.
//!
//! Nothing is injected or hooked: the engine writes its own log into the
//! profile's `files/appData/logs` directory and we only read it. Raw engine
//! lines are never logged by this module or its callers.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

/// The first line of the finalize the engine begins once settings and flags
/// have loaded. Matched on the prefix: the state number after it is the
/// engine's and has been `1` in every log, but nothing here depends on it.
const FINALIZE: &str = "[FLog::SingleSurfaceApp] Forcing finalize";

/// Render view release logged on the finalize thread inside
/// `~SurfaceController[_:1]`. Version 2.749.0.1427 logs `[2]`/`[4]`/`[6]`,
/// not `[1]`, so match the prefix before the index.
const RENDER_VIEW_DESTROYED: &str = "[FLog::Graphics] RenderView destroyed[";

/// The controller's destructor, which only runs once the finalize has finished.
const CONTROLLER_DESTROYED: &str = "~UgcExperienceController";

/// How long a finalize may go without its destructor before it is called stuck.
/// Healthy signed-in runs release the controller within ~3.5 s.
pub const FROZEN_AFTER: Duration = Duration::from_secs(10);

/// How many times one launch is restarted before giving up. Two, so a launch
/// makes at most three attempts.
pub const MAX_RESTARTS: u32 = 2;

/// How long to keep reading a new client's log before it stops being watched.
pub const WATCH_FOR: Duration = Duration::from_secs(120);

/// What the log shows so far. Pure over the text, and the whole of the format
/// knowledge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scan {
    /// The first `Forcing finalize` has not been logged yet.
    Undecided,
    /// It has, nothing released the first app's render view before it, and the
    /// controller's destructor has not followed. Frozen if it stays this way.
    Finalizing,
    /// The finalize is healthy: either the render view was released first, or
    /// the controller destructor has run.
    Healthy,
}

/// Read the log text so far. Only the first `Forcing finalize` decides, so a
/// later finalize (such as leaving a game) cannot change the verdict.
pub fn scan(log: &str) -> Scan {
    let mut render_view_released = false;
    let mut finalizing = false;
    for line in log.lines() {
        if !finalizing {
            if line.contains(RENDER_VIEW_DESTROYED) {
                render_view_released = true;
            } else if line.contains(FINALIZE) {
                if render_view_released {
                    return Scan::Healthy;
                }
                finalizing = true;
            }
        } else if line.contains(CONTROLLER_DESTROYED) {
            return Scan::Healthy;
        }
    }
    if finalizing {
        Scan::Finalizing
    } else {
        Scan::Undecided
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Undecided,
    Healthy,
    Frozen,
}

/// Turns successive [`Scan`]s into a verdict, because "no destructor yet" only
/// means frozen once it has been true for [`FROZEN_AFTER`]. `now` is time since
/// the watch began, supplied by the caller so the threshold is testable without
/// waiting. A decision, once made, stays made: a destructor line arriving while
/// a frozen client is being stopped must not un-declare it.
#[derive(Debug, Default)]
pub struct Watch {
    finalizing_since: Option<Duration>,
    decided: Option<Verdict>,
}

impl Watch {
    pub fn observe(&mut self, scan: Scan, now: Duration) -> Verdict {
        if let Some(verdict) = self.decided {
            return verdict;
        }
        let verdict = match scan {
            Scan::Undecided => Verdict::Undecided,
            Scan::Healthy => Verdict::Healthy,
            Scan::Finalizing => {
                let since = *self.finalizing_since.get_or_insert(now);
                if now.saturating_sub(since) >= FROZEN_AFTER {
                    Verdict::Frozen
                } else {
                    Verdict::Undecided
                }
            }
        };
        if verdict != Verdict::Undecided {
            self.decided = Some(verdict);
        }
        verdict
    }
}

/// What to do about a client that froze, given how many restarts this launch
/// has already used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Next {
    /// Start it again. `attempt` is the number of the launch about to happen,
    /// counting the first as 1, and `of` is how many there can be in all.
    Restart {
        attempt: u32,
        of: u32,
    },
    GiveUp,
}

pub fn after_freeze(restarts_so_far: u32) -> Next {
    if restarts_so_far >= MAX_RESTARTS {
        Next::GiveUp
    } else {
        Next::Restart {
            attempt: restarts_so_far + 2,
            of: MAX_RESTARTS + 1,
        }
    }
}

/// `TONIC_NO_FREEZE_RESTART=1|true|yes|on` turns the recovery off so a freeze
/// can be measured as a freeze rather than recovered from.
pub fn enabled(no_restart: Option<&str>) -> bool {
    let Some(value) = no_restart else {
        return true;
    };
    let lowered = value.trim().to_ascii_lowercase();
    !matches!(lowered.as_str(), "1" | "true" | "yes" | "on")
}

/// The newest `*.log` in `dir` written at or after `since`.
///
/// The `since` bound stops a relaunch reading the log of the client it just
/// stopped: that file is the newest in the directory and is by construction the
/// frozen shape, so without it every restart would be judged frozen on the
/// first poll.
pub fn newest_since(dir: &Path, since: SystemTime) -> Option<PathBuf> {
    let mut best: Option<(SystemTime, PathBuf)> = None;
    for entry in std::fs::read_dir(dir).ok()?.flatten() {
        let path = entry.path();
        if !path.extension().is_some_and(|ext| ext == "log") {
            continue;
        }
        let Ok(modified) = entry.metadata().and_then(|metadata| metadata.modified()) else {
            continue;
        };
        if modified < since {
            continue;
        }
        let replace = match &best {
            None => true,
            Some((time, _)) => modified > *time,
        };
        if replace {
            best = Some((modified, path));
        }
    }
    best.map(|(_, path)| path)
}

/// Read at most this much of a log. A frozen start is a few hundred lines and
/// a healthy one a few thousand; the cap bounds a log that is neither.
const READ_CAP: u64 = 8 * 1024 * 1024;

fn read_bounded(path: &Path) -> Option<String> {
    let file = std::fs::File::open(path).ok()?;
    let mut bytes = Vec::new();
    let mut limited = file.take(READ_CAP);
    limited.read_to_end(&mut bytes).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// Reads one client's log and keeps its [`Watch`].
pub struct Watcher {
    dir: PathBuf,
    since: SystemTime,
    began: Instant,
    watch: Watch,
}

impl Watcher {
    /// Begin watching a client whose log has not been written yet.
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self::since(dir.into(), SystemTime::now())
    }

    /// Begin watching a client spawned at `since` (take the timestamp before
    /// spawning so a log from the new client cannot predate it).
    pub fn since(dir: PathBuf, since: SystemTime) -> Self {
        Self {
            dir,
            since,
            began: Instant::now(),
            watch: Watch::default(),
        }
    }

    pub fn timed_out(&self) -> bool {
        self.began.elapsed() >= WATCH_FOR
    }

    /// Look at the log once. Every read failure is "nothing yet": the log does
    /// not exist for the first seconds of a start.
    pub fn poll(&mut self) -> Verdict {
        let Some(path) = newest_since(&self.dir, self.since) else {
            return Verdict::Undecided;
        };
        let Some(text) = read_bounded(&path) else {
            return Verdict::Undecided;
        };
        self.watch.observe(scan(&text), self.began.elapsed())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FROZEN: &str = "\
2026-12-20T23:45:09.739Z,1.739342,1e62ed40,6,Info [FLog::NativeDM] ... getFlags: success = true, payload's size = 1651706.
2026-12-20T23:45:10.680Z,2.680050,1e62ed40,6 [FLog::SurfaceController] SurfaceController[_:1]::~SurfaceController, count: 1
2026-12-20T23:45:10.680Z,2.680056,1e62ed40,6,Warning [FLog::SingleSurfaceApp] Forcing finalize experience coordinator with state 1
";

    const HEALTHY_PREFIX: &str = "\
2026-12-20T23:45:09.739Z,1.739342,1e62ed40,6,Info [FLog::NativeDM] ... getFlags: success = true, payload's size = 1651706.
2026-12-20T23:45:10.580Z,2.580050,1e62ed40,6,Warning [FLog::Graphics] RenderView destroyed[2] appExiting:false
2026-12-20T23:45:10.680Z,2.680056,1e62ed40,6,Warning [FLog::SingleSurfaceApp] Forcing finalize experience coordinator with state 1
";

    const DESTRUCTOR: &str =
        "2026-12-20T23:45:11.100Z,3.100000,66bae6c0,6,Info [FLog::UgcExperienceController] UgcExperienceController::~UgcExperienceController()\n";

    fn secs(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    #[test]
    fn a_log_before_the_finalize_is_undecided() {
        assert_eq!(scan(""), Scan::Undecided);
        assert_eq!(
            scan(
                "2026-12-20T23:45:09.739Z,1.739342,1e62ed40,6 [FLog::SurfaceController] \
                  SurfaceController::RenderJob::stepDataModelJob: No DM yet. Continue...\n"
            ),
            Scan::Undecided
        );
    }

    #[test]
    fn healthy_render_view_destroyed_prefix_with_index_two_is_healthy() {
        assert_eq!(scan(HEALTHY_PREFIX), Scan::Healthy);
        let mut watch = Watch::default();
        assert_eq!(
            watch.observe(scan(HEALTHY_PREFIX), secs(0)),
            Verdict::Healthy
        );
    }

    #[test]
    fn healthy_destructor_within_ten_seconds_is_healthy() {
        assert_eq!(scan(FROZEN), Scan::Finalizing);
        let mut watch = Watch::default();
        assert_eq!(
            watch.observe(scan(FROZEN), Duration::from_millis(100)),
            Verdict::Undecided
        );
        let finished = format!("{FROZEN}{DESTRUCTOR}");
        assert_eq!(scan(&finished), Scan::Healthy);
        assert_eq!(
            watch.observe(scan(&finished), Duration::from_millis(9_900)),
            Verdict::Healthy
        );
    }

    #[test]
    fn frozen_requires_ten_seconds_without_the_destructor() {
        assert_eq!(scan(FROZEN), Scan::Finalizing);
        let mut watch = Watch::default();
        assert_eq!(watch.observe(Scan::Finalizing, secs(1)), Verdict::Undecided);
        assert_eq!(
            watch.observe(Scan::Finalizing, Duration::from_millis(10_999)),
            Verdict::Undecided
        );
        assert_eq!(watch.observe(Scan::Finalizing, secs(11)), Verdict::Frozen);
        assert_eq!(FROZEN_AFTER, Duration::from_secs(10));
    }

    #[test]
    fn a_late_destructor_stays_frozen() {
        let mut watch = Watch::default();
        watch.observe(Scan::Finalizing, secs(0));
        assert_eq!(watch.observe(Scan::Finalizing, secs(10)), Verdict::Frozen);
        let finished = format!("{FROZEN}{DESTRUCTOR}");
        assert_eq!(watch.observe(scan(&finished), secs(11)), Verdict::Frozen);
    }

    #[test]
    fn a_second_forcing_finalize_is_ignored() {
        let second = format!(
            "{FROZEN}2026-12-20T23:45:12.000Z,4.000000,1e62ed40,6,Warning \
             [FLog::SingleSurfaceApp] Forcing finalize experience coordinator with state 1\n"
        );
        assert_eq!(scan(&second), Scan::Finalizing);
        // A healthy first finalize is not condemned by a later unaccompanied one.
        let later = format!(
            "{HEALTHY_PREFIX}2026-12-20T23:45:12.000Z,4.000000,1e62ed40,6,Warning \
             [FLog::SingleSurfaceApp] Forcing finalize experience coordinator with state 1\n"
        );
        assert_eq!(scan(&later), Scan::Healthy);
    }

    #[test]
    fn after_freeze_caps_at_two_restarts() {
        assert_eq!(after_freeze(0), Next::Restart { attempt: 2, of: 3 });
        assert_eq!(after_freeze(1), Next::Restart { attempt: 3, of: 3 });
        assert_eq!(after_freeze(2), Next::GiveUp);
        assert_eq!(after_freeze(7), Next::GiveUp);
        assert_eq!(MAX_RESTARTS, 2);
        assert_eq!(WATCH_FOR, Duration::from_secs(120));
    }

    #[test]
    fn relaunch_ignores_logs_older_than_the_spawn_time() {
        let dir =
            std::env::temp_dir().join(format!("tonic-freeze-core-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let old = dir.join("old_last.log");
        std::fs::write(&old, FROZEN).unwrap();
        std::fs::write(dir.join("notes.txt"), "not a log").unwrap();
        let after = SystemTime::now() + Duration::from_secs(60);
        assert_eq!(newest_since(&dir, after), None);
        assert_eq!(newest_since(&dir, SystemTime::UNIX_EPOCH), Some(old));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_explicit_off_values_disable_recovery() {
        for off in ["1", "true", "TRUE", "yes", "on", " on "] {
            assert!(!enabled(Some(off)), "{off:?}");
        }
        for on in [
            None,
            Some(""),
            Some("0"),
            Some("false"),
            Some("no"),
            Some("off"),
        ] {
            assert!(enabled(on), "{on:?}");
        }
    }
}
