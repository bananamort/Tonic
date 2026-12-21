//! Linux `/proc` process and per-thread telemetry for `[perf]` lines.
//!
//! CPU time comes from `/proc/self/stat` (`utime + stime`, in clock ticks) and
//! is turned into a per-instance vCPU percentage by dividing by wall elapsed
//! time. Resident memory and the kernel's peak high-water mark come from
//! `VmRSS` and `VmHWM` in `/proc/self/status`; the opt-in `--perf-threads`
//! breakdown also reads the rest of the memory fields, the live thread list,
//! and open file descriptors.
//!
//! The binary prints one summary line on exit and, when `--metrics-interval`
//! is non-zero, periodic interval lines from a detached background thread. The
//! `/proc` parsers and report shaping are pure so fixtures cover the tricky
//! fields without needing a real process.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

const TOP_THREADS: usize = 10;
const TOP_GROUPS: usize = 10;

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

/// One thread's parsed `/proc/self/task/<tid>/stat` entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThreadStat {
    pub tid: u64,
    pub comm: String,
    pub utime_ticks: u64,
    pub stime_ticks: u64,
}

impl ThreadStat {
    pub fn total_ticks(&self) -> u64 {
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

/// Parse `tid`, `comm`, `utime`, and `stime` from a
/// `/proc/self/task/<tid>/stat` line. `comm` can contain spaces and `)`, so
/// the command is delimited by the first `(` and the last `)`, and the numeric
/// field scan starts after that last `)`.
pub fn parse_thread_stat(text: &str) -> Option<ThreadStat> {
    let open = text.find('(')?;
    let close = text.rfind(')')?;
    if close < open {
        return None;
    }
    let tid = text.get(..open)?.trim().parse().ok()?;
    let comm = text.get(open + 1..close)?.to_string();
    let rest = text.get(close + 1..)?;
    let mut fields = rest.split_whitespace().skip(11);
    let utime_ticks = fields.next()?.parse().ok()?;
    let stime_ticks = fields.next()?.parse().ok()?;
    Some(ThreadStat {
        tid,
        comm,
        utime_ticks,
        stime_ticks,
    })
}

/// Memory and thread fields from `/proc/self/status`, in kibibytes where
/// applicable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ProcStatus {
    pub rss_kib: Option<u64>,
    pub hwm_kib: Option<u64>,
    pub rss_anon_kib: Option<u64>,
    pub rss_file_kib: Option<u64>,
    pub rss_shmem_kib: Option<u64>,
    pub threads: Option<u64>,
}

impl ProcStatus {
    pub fn rss_mib(self) -> Option<f64> {
        self.rss_kib.map(kib_to_mib)
    }

    pub fn hwm_mib(self) -> Option<f64> {
        self.hwm_kib.map(kib_to_mib)
    }

    pub fn anon_mib(self) -> Option<f64> {
        self.rss_anon_kib.map(kib_to_mib)
    }

    pub fn file_mib(self) -> Option<f64> {
        self.rss_file_kib.map(kib_to_mib)
    }

    pub fn shmem_mib(self) -> Option<f64> {
        self.rss_shmem_kib.map(kib_to_mib)
    }
}

fn kib_to_mib(kib: u64) -> f64 {
    kib as f64 / 1024.0
}

pub fn parse_proc_status(text: &str) -> ProcStatus {
    ProcStatus {
        rss_kib: parse_status_kib(text, "VmRSS:"),
        hwm_kib: parse_status_kib(text, "VmHWM:"),
        rss_anon_kib: parse_status_kib(text, "RssAnon:"),
        rss_file_kib: parse_status_kib(text, "RssFile:"),
        rss_shmem_kib: parse_status_kib(text, "RssShmem:"),
        threads: parse_status_count(text, "Threads:"),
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

fn parse_status_count(text: &str, key: &str) -> Option<u64> {
    for line in text.lines() {
        let mut fields = line.split_whitespace();
        if fields.next() != Some(key) {
            continue;
        }
        return fields.next()?.parse().ok();
    }
    None
}

/// Count entries in a directory. Used on `/proc/self/fd` for open descriptors;
/// exposed for tests against a fixture directory.
pub fn count_fds_in(dir: &Path) -> Option<u64> {
    let entries = std::fs::read_dir(dir).ok()?;
    Some(entries.filter_map(Result::ok).count() as u64)
}

/// Number of open file descriptors for this process. `read_dir` itself holds
/// one descriptor on `/proc/self/fd`, so subtract that bookkeeping entry.
pub fn read_fd_count() -> Option<u64> {
    count_fds_in(Path::new("/proc/self/fd")).map(|count| count.saturating_sub(1))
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

fn snapshot_threads() -> BTreeMap<u64, ThreadStat> {
    let mut out = BTreeMap::new();
    let Ok(tasks) = std::fs::read_dir("/proc/self/task") else {
        return out;
    };
    for entry in tasks.flatten() {
        let stat_path = entry.path().join("stat");
        let Ok(text) = std::fs::read_to_string(stat_path) else {
            continue;
        };
        if let Some(stat) = parse_thread_stat(&text) {
            out.insert(stat.tid, stat);
        }
    }
    out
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

/// One live thread's CPU share over a reporting interval.
#[derive(Debug, Clone, PartialEq)]
pub struct ThreadVcpu {
    pub tid: u64,
    pub comm: String,
    pub vcpu: f64,
    pub user_vcpu: f64,
    pub sys_vcpu: f64,
}

/// CPU share aggregated by thread `comm`.
#[derive(Debug, Clone, PartialEq)]
pub struct CommGroupVcpu {
    pub comm: String,
    pub vcpu: f64,
}

/// Per-thread breakdown for a reporting interval.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ThreadBreakdown {
    /// Live threads sorted by vCPU descending, then tid ascending.
    pub threads: Vec<ThreadVcpu>,
    /// `comm` groups sorted by vCPU descending, then name ascending.
    pub groups: Vec<CommGroupVcpu>,
    /// Sum of live-thread vCPU percentages.
    pub live_vcpu: f64,
    /// Process vCPU not covered by live threads at the end snapshot; this is
    /// CPU spent in threads that exited during the interval.
    pub unattributed_vcpu: f64,
}

/// Compute per-thread and grouped vCPU shares from two `/proc` snapshots.
///
/// Threads present at the end snapshot and absent from the start snapshot are
/// new and start from zero ticks. Threads that exited are deliberately not
/// guessed at per-thread: the difference between the process total and the sum
/// of live threads captures them as `unattributed_vcpu`, clamped at zero so
/// snapshot races cannot make it negative.
pub fn thread_breakdown(
    before: &BTreeMap<u64, ThreadStat>,
    after: &BTreeMap<u64, ThreadStat>,
    total_vcpu: f64,
    elapsed: Duration,
    ticks_per_sec: u64,
) -> ThreadBreakdown {
    let mut threads = Vec::with_capacity(after.len());
    let mut group_ticks: BTreeMap<String, u64> = BTreeMap::new();
    let mut live_total_ticks = 0u64;

    for (tid, end) in after {
        let (user_ticks, sys_ticks) = match before.get(tid) {
            Some(start) => (
                end.utime_ticks.saturating_sub(start.utime_ticks),
                end.stime_ticks.saturating_sub(start.stime_ticks),
            ),
            None => (end.utime_ticks, end.stime_ticks),
        };
        let total_ticks = user_ticks.saturating_add(sys_ticks);
        live_total_ticks = live_total_ticks.saturating_add(total_ticks);
        let group = group_ticks.entry(end.comm.clone()).or_default();
        *group = group.saturating_add(total_ticks);
        threads.push(ThreadVcpu {
            tid: *tid,
            comm: end.comm.clone(),
            vcpu: vcpu_percent(total_ticks, elapsed, ticks_per_sec),
            user_vcpu: vcpu_percent(user_ticks, elapsed, ticks_per_sec),
            sys_vcpu: vcpu_percent(sys_ticks, elapsed, ticks_per_sec),
        });
    }

    threads.sort_by(|a, b| b.vcpu.total_cmp(&a.vcpu).then_with(|| a.tid.cmp(&b.tid)));
    let mut groups: Vec<CommGroupVcpu> = group_ticks
        .into_iter()
        .map(|(comm, ticks)| CommGroupVcpu {
            comm,
            vcpu: vcpu_percent(ticks, elapsed, ticks_per_sec),
        })
        .collect();
    groups.sort_by(|a, b| b.vcpu.total_cmp(&a.vcpu).then_with(|| a.comm.cmp(&b.comm)));

    let live_vcpu = vcpu_percent(live_total_ticks, elapsed, ticks_per_sec);
    let unattributed_vcpu = (total_vcpu - live_vcpu).max(0.0);
    ThreadBreakdown {
        threads,
        groups,
        live_vcpu,
        unattributed_vcpu,
    }
}

fn sanitize_comm(comm: &str) -> String {
    let mut out = String::new();
    for c in comm.chars().take(32) {
        if c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | ':' | '/' | '+' | '@') {
            out.push(c);
        } else {
            out.push('_');
        }
    }
    if out.is_empty() {
        "unknown".to_string()
    } else {
        out
    }
}

fn format_mib(value: Option<f64>) -> String {
    match value {
        Some(mib) => format!("{mib:.1}MiB"),
        None => "n/a".to_string(),
    }
}

fn format_count(value: Option<u64>) -> String {
    match value {
        Some(count) => count.to_string(),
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

fn format_mem_line(status: ProcStatus, fds: Option<u64>) -> String {
    format!(
        "[perf] mem rss={} peak_rss={} anon={} file={} shmem={} threads={} fds={}",
        format_mib(status.rss_mib()),
        format_mib(status.hwm_mib()),
        format_mib(status.anon_mib()),
        format_mib(status.file_mib()),
        format_mib(status.shmem_mib()),
        format_count(status.threads),
        format_count(fds)
    )
}

fn format_assets_line(stats: crate::android::asset::AssetStats) -> String {
    let cached_mib = stats.cached_bytes as f64 / (1024.0 * 1024.0);
    format!(
        "[perf] assets opened={} materialized={} cached={cached_mib:.1}MiB",
        stats.opens, stats.materialized
    )
}

// Native EGL draw/swap counters reset when deferred draw-skip engages via apply_runtime_config.
fn format_egl_line(draw_counts: (u64, u64, u64), swap_counts: (u64, u64, u64)) -> String {
    let (draw_calls, draws_performed, draws_skipped) = draw_counts;
    let (swap_requests, swaps_performed, swaps_skipped) = swap_counts;
    format!(
        "[perf] egl draws={draws_performed}/{draw_calls} skipped={draws_skipped} \
         swaps={swaps_performed}/{swap_requests} skipped={swaps_skipped}"
    )
}

fn format_threads_grouped(breakdown: &ThreadBreakdown) -> String {
    let mut line = String::from("[perf] threads-grouped");
    for group in breakdown.groups.iter().take(TOP_GROUPS) {
        line.push_str(&format!(
            " {}={:.1}%",
            sanitize_comm(&group.comm),
            group.vcpu
        ));
    }
    line.push_str(&format!(" exited={:.1}%", breakdown.unattributed_vcpu));
    line
}

fn format_thread_lines(breakdown: &ThreadBreakdown) -> Vec<String> {
    let mut lines = Vec::with_capacity(1 + TOP_THREADS);
    lines.push(format_threads_grouped(breakdown));
    for thread in breakdown.threads.iter().take(TOP_THREADS) {
        lines.push(format!(
            "[perf] thread tid={} comm={} vcpu={:.1}% user={:.1}% sys={:.1}%",
            thread.tid,
            sanitize_comm(&thread.comm),
            thread.vcpu,
            thread.user_vcpu,
            thread.sys_vcpu
        ));
    }
    lines
}

fn print_metrics(line: &str) {
    println!("{line}");
    // Docker and supervisors often pipe stdout; flush so periodic interval
    // lines are visible immediately instead of waiting for a full buffer.
    let _ = std::io::stdout().flush();
}

fn print_thread_details(status: ProcStatus, breakdown: &ThreadBreakdown) {
    print_metrics(&format_mem_line(status, read_fd_count()));
    print_metrics(&format_assets_line(crate::android::asset::stats()));
    print_metrics(&format_egl_line(
        crate::graphics::current_draw_counts(),
        crate::graphics::current_swap_counts(),
    ));
    for line in format_thread_lines(breakdown) {
        print_metrics(&line);
    }
}

pub struct Metrics {
    start: Instant,
    start_ticks: Option<u64>,
    ticks_per_sec: u64,
    stop: Arc<AtomicBool>,
    perf_threads: bool,
    start_threads: Option<BTreeMap<u64, ThreadStat>>,
}

/// Record the baseline CPU ticks and start optional periodic `[perf]` logging.
/// `interval_secs == 0` means no periodic thread; exit summary is still printed
/// by [`Metrics::finish`]. `perf_threads` enables the opt-in `/proc` thread and
/// memory breakdown; when false no thread snapshots are taken.
pub fn start(interval_secs: u64, perf_threads: bool) -> Metrics {
    let start = Instant::now();
    let ticks_per_sec = clock_ticks_per_sec();
    let start_ticks = snapshot_ticks();
    let start_threads = perf_threads.then(snapshot_threads);
    let stop = Arc::new(AtomicBool::new(false));
    if interval_secs > 0 {
        let stop_thread = Arc::clone(&stop);
        let interval = Duration::from_secs(interval_secs);
        let interval_threads = start_threads.clone();
        let _ = std::thread::Builder::new()
            .name("tonic-perf".into())
            .spawn(move || {
                periodic(
                    interval,
                    start,
                    ticks_per_sec,
                    stop_thread,
                    perf_threads,
                    interval_threads,
                )
            });
    }
    Metrics {
        start,
        start_ticks,
        ticks_per_sec,
        stop,
        perf_threads,
        start_threads,
    }
}

fn periodic(
    interval: Duration,
    start: Instant,
    ticks_per_sec: u64,
    stop: Arc<AtomicBool>,
    perf_threads: bool,
    mut last_threads: Option<BTreeMap<u64, ThreadStat>>,
) {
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
        let interval_elapsed = now.saturating_duration_since(last_instant);
        let vcpu = vcpu_percent(delta, interval_elapsed, ticks_per_sec);
        let status = read_status();
        print_metrics(&format_metrics(
            "interval",
            now.saturating_duration_since(start),
            vcpu,
            status,
        ));
        if perf_threads {
            let now_threads = snapshot_threads();
            if let Some(before) = last_threads.as_ref() {
                let breakdown =
                    thread_breakdown(before, &now_threads, vcpu, interval_elapsed, ticks_per_sec);
                print_thread_details(status, &breakdown);
            }
            last_threads = Some(now_threads);
        }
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
        let status = read_status();
        print_metrics(&format_metrics("summary", elapsed, vcpu, status));
        if self.perf_threads {
            let end_threads = snapshot_threads();
            let empty = BTreeMap::new();
            let before = self.start_threads.as_ref().unwrap_or(&empty);
            let breakdown =
                thread_breakdown(before, &end_threads, vcpu, elapsed, self.ticks_per_sec);
            print_thread_details(status, &breakdown);
        }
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
    fn parses_thread_stat_with_spaces_and_closing_paren_in_comm() {
        let line = "4321 (worker ) guest) S 1 2 3 4 5 6 7 8 9 10 1234 56 0 0 0 0 0 0";
        let parsed = parse_thread_stat(line).expect("thread stat fixture must parse");
        assert_eq!(parsed.tid, 4321);
        assert_eq!(parsed.comm, "worker ) guest");
        assert_eq!(parsed.utime_ticks, 1234);
        assert_eq!(parsed.stime_ticks, 56);
        assert_eq!(parsed.total_ticks(), 1290);

        assert_eq!(parse_thread_stat("no parens"), None);
        assert_eq!(parse_thread_stat("(nested) S 1 2 3"), None);
        assert_eq!(parse_thread_stat("1 (x) S 1 2 3"), None);
        assert_eq!(
            parse_thread_stat("1 (x) S 1 2 3 4 5 6 7 8 9 10 5 nope"),
            None
        );
        assert_eq!(
            parse_thread_stat("1 (x) S 1 2 3 4 5 6 7 8 9 10 nope 6"),
            None
        );
    }

    #[test]
    fn parses_vmrss_and_full_memory_status_fixture() {
        let status = "\
Name:\ttonic-runtime
VmPeak:\t   2000000 kB
VmSize:\t   1500000 kB
VmHWM:\t    234567 kB
VmRSS:\t    123456 kB
RssAnon:\t     1000 kB
RssFile:\t     2000 kB
RssShmem:\t     3000 kB
Threads:\t42
";
        let parsed = parse_proc_status(status);
        assert_eq!(parsed.rss_kib, Some(123_456));
        assert_eq!(parsed.hwm_kib, Some(234_567));
        assert_eq!(parsed.rss_anon_kib, Some(1000));
        assert_eq!(parsed.rss_file_kib, Some(2000));
        assert_eq!(parsed.rss_shmem_kib, Some(3000));
        assert_eq!(parsed.threads, Some(42));
        assert_eq!(parsed.rss_mib(), Some(120.5625));
        assert_eq!(parsed.hwm_mib(), Some(229.0693359375));
        assert!((parsed.anon_mib().unwrap() - 0.9765625).abs() < f64::EPSILON);
        assert!((parsed.file_mib().unwrap() - 1.953125).abs() < f64::EPSILON);
        assert!((parsed.shmem_mib().unwrap() - 2.9296875).abs() < f64::EPSILON);

        let missing = parse_proc_status("Name:\tx\nVmRSS:\t64 kB\n");
        assert_eq!(missing.rss_kib, Some(64));
        assert_eq!(missing.hwm_kib, None);
        assert_eq!(missing.rss_anon_kib, None);
        assert_eq!(missing.threads, None);
        assert_eq!(parse_status_kib("VmRSS:\tbad kB\n", "VmRSS:"), None);
        assert_eq!(parse_status_kib("VmRSS:\t64 MB\n", "VmRSS:"), None);
        assert_eq!(parse_status_count("Threads:\tbad\n", "Threads:"), None);
        assert_eq!(parse_proc_status(""), ProcStatus::default());
    }

    #[test]
    fn counts_entries_in_a_directory_for_fd_telemetry() {
        let dir = std::env::temp_dir().join(format!("tonic-perf-fd-count-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(count_fds_in(&dir), Some(0));
        for name in ["a", "b", "c"] {
            std::fs::write(dir.join(name), b"").unwrap();
        }
        assert_eq!(count_fds_in(&dir), Some(3));
        assert_eq!(count_fds_in(&dir.join("missing")), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn vcpu_percent_is_process_cpu_time_over_wall_time() {
        assert_eq!(vcpu_percent(100, Duration::from_secs(10), 100), 10.0);
        assert_eq!(vcpu_percent(250, Duration::from_secs(2), 100), 125.0);
        assert_eq!(vcpu_percent(100, Duration::ZERO, 100), 0.0);
        assert_eq!(vcpu_percent(100, Duration::from_secs(1), 0), 0.0);
    }

    fn thread(tid: u64, comm: &str, user: u64, sys: u64) -> ThreadStat {
        ThreadStat {
            tid,
            comm: comm.to_string(),
            utime_ticks: user,
            stime_ticks: sys,
        }
    }

    fn assert_close(actual: f64, expected: f64) {
        assert!(
            (actual - expected).abs() < 1e-9,
            "expected {expected}, got {actual}"
        );
    }

    #[test]
    fn thread_breakdown_computes_deltas_groups_and_exited_cpu() {
        // tid 4 is in the start snapshot but never reaches the end snapshot,
        // so it is only represented through the total/process residual.
        let before: BTreeMap<u64, ThreadStat> = [
            (1, thread(1, "RenderThread", 100, 50)),
            (2, thread(2, "HttpClient", 10, 5)),
            (4, thread(4, "ShortLived", 0, 0)),
        ]
        .into_iter()
        .collect();
        let after: BTreeMap<u64, ThreadStat> = [
            (1, thread(1, "RenderThread", 150, 70)),
            (2, thread(2, "HttpClient", 20, 15)),
            // New thread: its counters start from zero, not from a stale peer.
            (3, thread(3, "HttpClient", 30, 10)),
        ]
        .into_iter()
        .collect();

        // Live deltas: tid 1 = 70 ticks, tid 2 = 20, tid 3 = 40 (total 130).
        // Process total = 150 ticks over 1s at 100 ticks/s => 150% vCPU.
        let breakdown = thread_breakdown(&before, &after, 150.0, Duration::from_secs(1), 100);

        assert_eq!(breakdown.threads.len(), 3);
        assert_eq!(breakdown.threads[0].tid, 1);
        assert_eq!(breakdown.threads[0].comm, "RenderThread");
        assert_close(breakdown.threads[0].vcpu, 70.0);
        assert_close(breakdown.threads[0].user_vcpu, 50.0);
        assert_close(breakdown.threads[0].sys_vcpu, 20.0);
        assert_eq!(breakdown.threads[1].tid, 3);
        assert_close(breakdown.threads[1].vcpu, 40.0);
        assert_close(breakdown.threads[1].user_vcpu, 30.0);
        assert_close(breakdown.threads[1].sys_vcpu, 10.0);
        assert_eq!(breakdown.threads[2].tid, 2);
        assert_close(breakdown.threads[2].vcpu, 20.0);
        assert_close(breakdown.threads[2].user_vcpu, 10.0);
        assert_close(breakdown.threads[2].sys_vcpu, 10.0);

        assert_eq!(breakdown.groups.len(), 2);
        assert_eq!(breakdown.groups[0].comm, "RenderThread");
        assert_close(breakdown.groups[0].vcpu, 70.0);
        assert_eq!(breakdown.groups[1].comm, "HttpClient");
        assert_close(breakdown.groups[1].vcpu, 60.0);
        assert_close(breakdown.live_vcpu, 130.0);
        assert_close(breakdown.unattributed_vcpu, 20.0);
    }

    #[test]
    fn unattributed_vcpu_is_clamped_and_groups_break_ties_by_name() {
        let before: BTreeMap<u64, ThreadStat> = BTreeMap::new();
        let after: BTreeMap<u64, ThreadStat> = [
            (1, thread(1, "zeta", 10, 0)),
            (2, thread(2, "alpha", 10, 0)),
            (3, thread(3, "saturating", 1, 0)),
        ]
        .into_iter()
        .collect();
        let breakdown = thread_breakdown(&before, &after, 5.0, Duration::from_secs(1), 100);
        assert_close(breakdown.live_vcpu, 21.0);
        assert_eq!(breakdown.unattributed_vcpu, 0.0);
        assert_eq!(breakdown.groups[0].comm, "alpha");
        assert_eq!(breakdown.groups[1].comm, "zeta");
        assert_eq!(breakdown.groups[2].comm, "saturating");
        assert_eq!(breakdown.threads[0].tid, 1);
        assert_eq!(breakdown.threads[1].tid, 2);

        // A start snapshot ahead of the end (pid reuse or a bad fixture) must
        // saturate at zero rather than wrap.
        let mut started = BTreeMap::new();
        started.insert(9, thread(9, "reused", 100, 100));
        let mut ended = BTreeMap::new();
        ended.insert(9, thread(9, "reused", 1, 1));
        let wrapped = thread_breakdown(&started, &ended, 0.0, Duration::from_secs(1), 100);
        assert_eq!(wrapped.threads[0].vcpu, 0.0);
        assert_eq!(wrapped.live_vcpu, 0.0);
        assert_eq!(wrapped.unattributed_vcpu, 0.0);
    }

    #[test]
    fn formatted_lines_carry_the_perf_prefix_and_units() {
        let status = ProcStatus {
            rss_kib: Some(12 * 1024),
            hwm_kib: Some(24 * 1024),
            rss_anon_kib: Some(2 * 1024),
            rss_file_kib: Some(3 * 1024),
            rss_shmem_kib: Some(4 * 1024),
            threads: Some(42),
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

        let mem = format_mem_line(status, Some(7));
        assert_eq!(
            mem,
            "[perf] mem rss=12.0MiB peak_rss=24.0MiB anon=2.0MiB file=3.0MiB \
             shmem=4.0MiB threads=42 fds=7"
        );
        let missing_mem = format_mem_line(ProcStatus::default(), None);
        assert_eq!(
            missing_mem,
            "[perf] mem rss=n/a peak_rss=n/a anon=n/a file=n/a shmem=n/a threads=n/a fds=n/a"
        );

        let assets = format_assets_line(crate::android::asset::AssetStats {
            opens: 3,
            materialized: 2,
            cached_bytes: 1536 * 1024,
        });
        assert_eq!(
            assets,
            "[perf] assets opened=3 materialized=2 cached=1.5MiB"
        );

        let egl = format_egl_line((10, 4, 6), (12, 3, 9));
        assert_eq!(egl, "[perf] egl draws=4/10 skipped=6 swaps=3/12 skipped=9");
    }

    #[test]
    fn grouped_and_per_thread_lines_are_sanitized_and_capped_at_ten() {
        let mut groups = Vec::new();
        let mut threads = Vec::new();
        for i in 0..12u64 {
            groups.push(CommGroupVcpu {
                comm: if i == 0 {
                    "Render\nThread".into()
                } else {
                    format!("group{i}")
                },
                vcpu: (20 - i) as f64,
            });
            threads.push(ThreadVcpu {
                tid: 100 + i,
                comm: if i == 0 {
                    "Render )Thread".into()
                } else {
                    format!("thread{i}")
                },
                vcpu: (20 - i) as f64,
                user_vcpu: (15_i64 - i as i64) as f64,
                sys_vcpu: (5_i64 - i as i64) as f64,
            });
        }
        let breakdown = ThreadBreakdown {
            threads,
            groups,
            live_vcpu: 80.0,
            unattributed_vcpu: 6.5,
        };
        let grouped = format_threads_grouped(&breakdown);
        assert!(grouped.starts_with("[perf] threads-grouped "), "{grouped}");
        assert!(grouped.contains("Render_Thread=20.0%"), "{grouped}");
        assert!(grouped.contains(" exited=6.5%"), "{grouped}");
        assert!(!grouped.contains('\n'), "sanitized line must stay one line");
        assert_eq!(
            grouped.matches(" group").count(),
            9,
            "only top 10 groups including the first may appear: {grouped}"
        );

        let lines = format_thread_lines(&breakdown);
        assert_eq!(lines.len(), 11, "one grouped line plus top 10 threads");
        assert!(lines[1].starts_with("[perf] thread "), "{}", lines[1]);
        assert!(
            lines[1].contains("tid=100 comm=Render__Thread vcpu=20.0% user=15.0% sys=5.0%"),
            "{}",
            lines[1]
        );
        assert!(lines.iter().all(|l| !l.contains('\n')));
        assert!(lines[10].contains("tid=109"), "{}", lines[10]);
        assert!(!lines.iter().any(|l| l.contains("tid=110")));
    }

    #[test]
    fn live_proc_snapshot_is_available_on_linux() {
        if cfg!(target_os = "linux") {
            assert!(snapshot_ticks().is_some(), "/proc/self/stat must parse");
            let status = read_status();
            assert!(status.rss_kib.is_some(), "/proc/self/status must parse");
            assert!(
                status.threads.is_some_and(|n| n >= 1),
                "status must report a thread count"
            );
            assert!(
                !snapshot_threads().is_empty(),
                "/proc/self/task must list at least this thread"
            );
            assert!(read_fd_count().is_some(), "/proc/self/fd must be readable");
        }
    }
}
