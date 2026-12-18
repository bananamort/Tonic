//! Linux `/proc` process telemetry for `[perf]` lines.
//!
//! CPU time comes from `/proc/self/stat` (`utime + stime`, in clock ticks) and
//! is turned into a per-instance vCPU percentage by dividing by wall elapsed
//! time. Resident memory and the kernel's peak high-water mark come from
//! `VmRSS` and `VmHWM` in `/proc/self/status`.
//!
//! The binary prints one summary line on exit and, when `--metrics-interval`
//! is non-zero, periodic interval lines from a detached background thread. The
//! `/proc` parsers are pure so fixtures cover the tricky fields without needing
//! a real process.

use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The CPU-time fields we read from `/proc/self/stat`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProcStat {
    pub utime_ticks: u64,
    pub stime_ticks: u64,
}

impl ProcStat {
    pub fn total_ticks(self) -> u64 {
        self.utime_ticks.saturating_add(self.stime_ticks)
    }
}

/// Parse the process `utime`/`stime` fields (14 and 15) from `/proc/self/stat`.
/// `comm` is enclosed in parentheses and may itself contain spaces or `)`, so
/// the field scan starts after the last `)`.
pub fn parse_proc_stat(text: &str) -> Option<ProcStat> {
    let close = text.rfind(')')?;
    let rest = text.get(close + 1..)?;
    let mut fields = rest.split_whitespace().skip(11);
    let utime_ticks = fields.next()?.parse().ok()?;
    let stime_ticks = fields.next()?.parse().ok()?;
    Some(ProcStat {
        utime_ticks,
        stime_ticks,
    })
}

/// `VmRSS` and `VmHWM` from `/proc/self/status`, in kibibytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ProcStatus {
    pub rss_kib: Option<u64>,
    pub hwm_kib: Option<u64>,
}

impl ProcStatus {
    pub fn rss_mib(self) -> Option<f64> {
        self.rss_kib.map(kib_to_mib)
    }

    pub fn hwm_mib(self) -> Option<f64> {
        self.hwm_kib.map(kib_to_mib)
    }
}

fn kib_to_mib(kib: u64) -> f64 {
    kib as f64 / 1024.0
}

pub fn parse_proc_status(text: &str) -> ProcStatus {
    ProcStatus {
        rss_kib: parse_status_kib(text, "VmRSS:"),
        hwm_kib: parse_status_kib(text, "VmHWM:"),
    }
}

fn parse_status_kib(text: &str, key: &str) -> Option<u64> {
    for line in text.lines() {
        let mut fields = line.split_whitespace();
        if fields.next() != Some(key) {
            continue;
        }
        let value: u64 = fields.next()?.parse().ok()?;
        if fields.next().is_some_and(|unit| unit != "kB") {
            return None;
        }
        return Some(value);
    }
    None
}

/// Convert a CPU-tick delta over wall time into a percentage of one vCPU.
pub fn vcpu_percent(delta_ticks: u64, elapsed: Duration, ticks_per_sec: u64) -> f64 {
    if ticks_per_sec == 0 || elapsed.is_zero() {
        return 0.0;
    }
    delta_ticks as f64 / ticks_per_sec as f64 / elapsed.as_secs_f64() * 100.0
}

fn clock_ticks_per_sec() -> u64 {
    // SAFETY: `sysconf` reads a process constant and takes no pointers.
    let value = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
    if value > 0 {
        value as u64
    } else {
        100
    }
}

fn snapshot_ticks() -> Option<u64> {
    let text = std::fs::read_to_string("/proc/self/stat").ok()?;
    parse_proc_stat(&text).map(ProcStat::total_ticks)
}

fn read_status() -> ProcStatus {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .map(|text| parse_proc_status(&text))
        .unwrap_or_default()
}

/// Current RSS/peak RSS snapshot for control-status responses.
pub fn self_status() -> ProcStatus {
    read_status()
}

fn format_mib(value: Option<f64>) -> String {
    match value {
        Some(mib) => format!("{mib:.1}MiB"),
        None => "n/a".to_string(),
    }
}

fn format_metrics(prefix: &str, elapsed: Duration, vcpu: f64, status: ProcStatus) -> String {
    format!(
        "[perf] {prefix} elapsed={:.1}s vcpu={:.1}% rss={} peak_rss={}",
        elapsed.as_secs_f64(),
        vcpu,
        format_mib(status.rss_mib()),
        format_mib(status.hwm_mib())
    )
}

fn print_metrics(line: &str) {
    println!("{line}");
    // Docker and supervisors often pipe stdout; flush so periodic interval
    // lines are visible immediately instead of waiting for a full buffer.
    let _ = std::io::stdout().flush();
}

pub struct Metrics {
    start: Instant,
    start_ticks: Option<u64>,
    ticks_per_sec: u64,
    stop: Arc<AtomicBool>,
}

/// Record the baseline CPU ticks and start optional periodic `[perf]` logging.
/// `interval_secs == 0` means no periodic thread; exit summary is still printed
/// by [`Metrics::finish`].
pub fn start(interval_secs: u64) -> Metrics {
    let start = Instant::now();
    let ticks_per_sec = clock_ticks_per_sec();
    let start_ticks = snapshot_ticks();
    let stop = Arc::new(AtomicBool::new(false));
    if interval_secs > 0 {
        let stop_thread = Arc::clone(&stop);
        let interval = Duration::from_secs(interval_secs);
        let _ = std::thread::Builder::new()
            .name("tonic-perf".into())
            .spawn(move || periodic(interval, start, ticks_per_sec, stop_thread));
    }
    Metrics {
        start,
        start_ticks,
        ticks_per_sec,
        stop,
    }
}

fn periodic(interval: Duration, start: Instant, ticks_per_sec: u64, stop: Arc<AtomicBool>) {
    let mut last_instant = Instant::now();
    let mut last_ticks = snapshot_ticks();
    loop {
        let deadline = last_instant + interval;
        while Instant::now() < deadline {
            if stop.load(Ordering::Relaxed) {
                return;
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            std::thread::sleep(remaining.min(Duration::from_millis(100)));
        }
        if stop.load(Ordering::Relaxed) {
            return;
        }
        let now = Instant::now();
        let now_ticks = snapshot_ticks();
        let delta = match (last_ticks, now_ticks) {
            (Some(before), Some(after)) => after.saturating_sub(before),
            _ => 0,
        };
        let vcpu = vcpu_percent(
            delta,
            now.saturating_duration_since(last_instant),
            ticks_per_sec,
        );
        let status = read_status();
        print_metrics(&format_metrics(
            "interval",
            now.saturating_duration_since(start),
            vcpu,
            status,
        ));
        last_instant = now;
        last_ticks = now_ticks;
    }
}

impl Metrics {
    /// Print the exit `[perf]` summary and stop the periodic thread.
    pub fn finish(&self) {
        self.stop.store(true, Ordering::Relaxed);
        let elapsed = self.start.elapsed();
        let end_ticks = snapshot_ticks();
        let delta = match (self.start_ticks, end_ticks) {
            (Some(before), Some(after)) => after.saturating_sub(before),
            _ => 0,
        };
        let vcpu = vcpu_percent(delta, elapsed, self.ticks_per_sec);
        print_metrics(&format_metrics("summary", elapsed, vcpu, read_status()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_stat_fields_after_a_comm_with_spaces_and_parentheses() {
        let line = "4321 (tonic ) guest) S 1 2 3 4 5 6 7 8 9 10 1234 56 0 0 0 0 0 0";
        let parsed = parse_proc_stat(line).expect("stat fixture must parse");
        assert_eq!(parsed.utime_ticks, 1234);
        assert_eq!(parsed.stime_ticks, 56);
        assert_eq!(parsed.total_ticks(), 1290);

        assert_eq!(parse_proc_stat("no parens"), None);
        assert_eq!(parse_proc_stat("1 (x) S 1 2 3"), None);
        assert_eq!(parse_proc_stat("1 (x) S 1 2 3 4 5 6 7 8 9 10 x 2"), None);
    }

    #[test]
    fn parses_vmrss_and_vmhwm_from_status_fixture() {
        let status = "\
Name:\ttonic-runtime
VmPeak:\t   2000000 kB
VmSize:\t   1500000 kB
VmHWM:\t    234567 kB
VmRSS:\t    123456 kB
RssAnon:\t     1000 kB
";
        let parsed = parse_proc_status(status);
        assert_eq!(parsed.rss_kib, Some(123_456));
        assert_eq!(parsed.hwm_kib, Some(234_567));
        assert_eq!(parsed.rss_mib(), Some(120.5625));
        assert_eq!(parsed.hwm_mib(), Some(229.0693359375));

        let missing = parse_proc_status("Name:\tx\nVmRSS:\t64 kB\n");
        assert_eq!(missing.rss_kib, Some(64));
        assert_eq!(missing.hwm_kib, None);
        assert_eq!(parse_status_kib("VmRSS:\tbad kB\n", "VmRSS:"), None);
        assert_eq!(parse_status_kib("VmRSS:\t64 MB\n", "VmRSS:"), None);
        assert_eq!(parse_proc_status(""), ProcStatus::default());
    }

    #[test]
    fn vcpu_percent_is_process_cpu_time_over_wall_time() {
        assert_eq!(vcpu_percent(100, Duration::from_secs(10), 100), 10.0);
        assert_eq!(vcpu_percent(250, Duration::from_secs(2), 100), 125.0);
        assert_eq!(vcpu_percent(100, Duration::ZERO, 100), 0.0);
        assert_eq!(vcpu_percent(100, Duration::from_secs(1), 0), 0.0);
    }

    #[test]
    fn formatted_lines_carry_the_perf_prefix_and_units() {
        let status = ProcStatus {
            rss_kib: Some(12 * 1024),
            hwm_kib: Some(24 * 1024),
        };
        let line = format_metrics("summary", Duration::from_millis(1500), 10.0, status);
        assert!(line.starts_with("[perf] summary "), "{line}");
        for needle in [
            "elapsed=1.5s",
            "vcpu=10.0%",
            "rss=12.0MiB",
            "peak_rss=24.0MiB",
        ] {
            assert!(line.contains(needle), "missing {needle:?} in {line}");
        }
        let unknown = format_metrics(
            "interval",
            Duration::from_secs(1),
            0.0,
            ProcStatus::default(),
        );
        assert!(unknown.contains("rss=n/a"), "{unknown}");
        assert!(unknown.contains("peak_rss=n/a"), "{unknown}");
    }

    #[test]
    fn live_proc_snapshot_is_available_on_linux() {
        if cfg!(target_os = "linux") {
            assert!(snapshot_ticks().is_some(), "/proc/self/stat must parse");
            assert!(
                read_status().rss_kib.is_some(),
                "/proc/self/status must parse"
            );
        }
    }
}
