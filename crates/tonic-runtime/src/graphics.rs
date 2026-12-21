//! Safe Rust wrapper around the Phase 1A headless EGL/GLES3 adapter and the
//! CPU tuning configuration.
//!
//! Defaults keep Phase 1's behavior: `minimal` uses a `64x64` render target,
//! skips `eglSwapBuffers`, paces at `5` FPS and reports a `1280x720` virtual
//! viewport. Every lever is overridable from the CLI and logged at startup as a
//! single resolved `[tuning]` line. Linux/Mesa/allocator knobs default to
//! conservative values in `minimal` and full quality in `cpu-render`.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use tonic_core::ipc::GraphicsMode;
use tonic_linker_sys::headless::{
    self, HeadlessConfig, HeadlessEgl, DRAW_SKIP_ALL, DRAW_SKIP_EVERY_N, DRAW_SKIP_OFF,
};
pub use tonic_linker_sys::headless::{HeadlessEglStats, HeadlessFrame, HeadlessMode};

pub const DEFAULT_VIRTUAL_WIDTH: i32 = 1280;
pub const DEFAULT_VIRTUAL_HEIGHT: i32 = 720;
pub const DEFAULT_FPS: u16 = 5;
pub const MIN_FPS: u16 = 1;
pub const MAX_FPS: u16 = 240;
pub const MINIMAL_TARGET_SIZE: i32 = 64;
pub const MIN_RENDER_SCALE: f64 = 0.05;
pub const MAX_RENDER_SCALE: f64 = 1.0;
pub const MIN_DIMENSION: i32 = 1;
pub const MAX_DIMENSION: i32 = 16384;

/// Parse `--graphics-mode` values for the headless worker.
pub fn parse_mode(text: &str) -> Option<GraphicsMode> {
    match text.trim().to_ascii_lowercase().as_str() {
        "minimal" => Some(GraphicsMode::Minimal),
        "cpu-render" | "cpu_render" | "cpurender" => Some(GraphicsMode::CpuRender),
        _ => None,
    }
}

pub fn mode_label(mode: GraphicsMode) -> &'static str {
    match mode {
        GraphicsMode::Minimal => "minimal",
        GraphicsMode::CpuRender => "cpu-render",
    }
}

/// Whether startup has progressed far enough to engage a deferred draw-skip
/// policy. Mirrors `game_launch::should_dispatch_launch`: a clean flag load
/// reaches its interactive home on the first shell, while a flag failure is
/// followed by the late post-settings/retry handshake that starts a second
/// app shell, so readiness comes from `home_ready >= 2`.
pub fn startup_draw_skip_ready(home_ready: u32, flags_failed: u32, home_interactive: bool) -> bool {
    home_ready >= 2 || (flags_failed == 0 && home_interactive)
}

/// Parse a `<WxH>` viewport or render size, enforcing positive bounds.
pub fn parse_dimensions(text: &str) -> Result<(i32, i32), String> {
    let trimmed = text.trim();
    let (width_text, height_text) = trimmed
        .split_once('x')
        .or_else(|| trimmed.split_once('X'))
        .ok_or_else(|| format!("dimensions {text:?} must be WxH"))?;
    let width = parse_dimension(width_text.trim(), "width")?;
    let height = parse_dimension(height_text.trim(), "height")?;
    Ok((width, height))
}

fn parse_dimension(text: &str, what: &str) -> Result<i32, String> {
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return Err(format!("{what} must be a positive integer, got {text:?}"));
    }
    let value: i32 = text
        .parse()
        .map_err(|_| format!("{what} {text:?} is out of range"))?;
    if !(MIN_DIMENSION..=MAX_DIMENSION).contains(&value) {
        return Err(format!(
            "{what} must be between {MIN_DIMENSION} and {MAX_DIMENSION}, got {value}"
        ));
    }
    Ok(value)
}

fn validate_dimensions(what: &str, dimensions: (i32, i32)) -> Result<(), String> {
    let (width, height) = dimensions;
    if !(MIN_DIMENSION..=MAX_DIMENSION).contains(&width)
        || !(MIN_DIMENSION..=MAX_DIMENSION).contains(&height)
    {
        return Err(format!(
            "{what} must be between {MIN_DIMENSION} and {MAX_DIMENSION} on both axes, got {width}x{height}"
        ));
    }
    Ok(())
}

/// How draw calls (`glDrawArrays` / `glDrawElements`) are skipped.
///
/// `EveryN(n)` performs the first draw call of every group of `n` and skips
/// the rest, so the first render step always draws even when opting in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DrawSkip {
    #[default]
    Off,
    All,
    EveryN(u32),
}

impl DrawSkip {
    /// Largest accepted draw-skip count. The native configure boundary takes
    /// an `int`, so values above `i32::MAX` must be refused before they can
    /// wrap negative.
    pub const MAX_DRAW_SKIP: u32 = i32::MAX as u32;

    /// Parse `--skip-draws <off|all|every-n>`.
    pub fn parse_skip_draws(text: &str) -> Option<Self> {
        let lowered = text.trim().to_ascii_lowercase();
        match lowered.as_str() {
            "off" => Some(Self::Off),
            "all" => Some(Self::All),
            _ => {
                let count = lowered.strip_prefix("every-")?.parse::<u32>().ok()?;
                match count {
                    0 => None,
                    1 => Some(Self::Off),
                    n if n <= Self::MAX_DRAW_SKIP => Some(Self::EveryN(n)),
                    _ => None,
                }
            }
        }
    }

    /// Parse `--draw-skip <N>`, where `1` is off (the default) and
    /// `2..=i32::MAX` keeps one draw call in every `N`.
    pub fn parse_draw_skip(text: &str) -> Option<Self> {
        let count: u32 = text.trim().parse().ok()?;
        match count {
            0 => None,
            1 => Some(Self::Off),
            n if n <= Self::MAX_DRAW_SKIP => Some(Self::EveryN(n)),
            _ => None,
        }
    }

    pub fn default_for(mode: GraphicsMode) -> Self {
        match mode {
            GraphicsMode::Minimal => Self::Off,
            GraphicsMode::CpuRender => Self::Off,
        }
    }

    pub fn label(self) -> String {
        match self {
            Self::Off => "off".into(),
            Self::All => "all".into(),
            Self::EveryN(count) => format!("every-{count}"),
        }
    }

    pub fn native(self) -> (i32, i32) {
        match self {
            Self::Off => (DRAW_SKIP_OFF, 1),
            Self::All => (DRAW_SKIP_ALL, 1),
            Self::EveryN(count) => (DRAW_SKIP_EVERY_N, i32::try_from(count).unwrap_or(i32::MAX)),
        }
    }
}

pub const MIN_LLVMPIPE_THREADS: u16 = 1;
pub const MAX_LLVMPIPE_THREADS: u16 = 64;
pub const MIN_MALLOC_ARENA_MAX: u16 = 1;
pub const MAX_MALLOC_ARENA_MAX: u16 = 64;

/// Mesa llvmpipe worker-thread selection (`LP_NUM_THREADS`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LlvmpipeThreads {
    /// Leave the choice to Mesa / the inherited environment.
    Auto,
    /// Restrict llvmpipe to this many worker threads.
    Count(u16),
}

impl LlvmpipeThreads {
    pub fn parse(text: &str) -> Option<Self> {
        let trimmed = text.trim();
        if trimmed.eq_ignore_ascii_case("auto") {
            return Some(Self::Auto);
        }
        let count: u16 = trimmed.parse().ok()?;
        (MIN_LLVMPIPE_THREADS..=MAX_LLVMPIPE_THREADS)
            .contains(&count)
            .then_some(Self::Count(count))
    }

    pub fn default_for(mode: GraphicsMode) -> Self {
        match mode {
            GraphicsMode::Minimal => Self::Count(1),
            GraphicsMode::CpuRender => Self::Auto,
        }
    }

    pub fn label(self) -> String {
        match self {
            Self::Auto => "auto".to_string(),
            Self::Count(count) => count.to_string(),
        }
    }
}

/// glibc malloc arena cap (`M_ARENA_MAX`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MallocArenaMax {
    /// Leave the allocator default / inherited environment alone when omitted;
    /// when explicitly selected, reset `M_ARENA_MAX` to glibc's automatic policy.
    Auto,
    /// Cap arenas with `mallopt(M_ARENA_MAX, n)`.
    Count(u16),
}

impl MallocArenaMax {
    pub fn parse(text: &str) -> Option<Self> {
        let trimmed = text.trim();
        if trimmed.eq_ignore_ascii_case("auto") {
            return Some(Self::Auto);
        }
        let count: u16 = trimmed.parse().ok()?;
        (MIN_MALLOC_ARENA_MAX..=MAX_MALLOC_ARENA_MAX)
            .contains(&count)
            .then_some(Self::Count(count))
    }

    pub fn default_for(mode: GraphicsMode) -> Self {
        match mode {
            GraphicsMode::Minimal => Self::Count(2),
            GraphicsMode::CpuRender => Self::Auto,
        }
    }

    pub fn label(self) -> String {
        match self {
            Self::Auto => "auto".to_string(),
            Self::Count(count) => count.to_string(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LlvmpipeEnvAction {
    Set(u16),
    Remove,
    Keep,
}

/// Effective process-level Linux/Mesa/allocator settings, resolved before any
/// threads are spawned and printed in `[tuning]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessTuning {
    pub llvmpipe_threads: String,
    pub malloc_arena_max: String,
    llvmpipe_env: LlvmpipeEnvAction,
    malloc_arena_max_count: Option<u16>,
}

fn env_override(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|value| !value.is_empty())
}

/// Keep an inherited environment value on a single bounded `[tuning]` field.
fn sanitize_env_label(value: &str) -> String {
    const MAX_LABEL_CHARS: usize = 32;
    value
        .chars()
        .take(MAX_LABEL_CHARS)
        .map(|ch| {
            if ch.is_whitespace() || ch.is_control() {
                '_'
            } else {
                ch
            }
        })
        .collect()
}

impl ProcessTuning {
    fn apply(&self) {
        match self.llvmpipe_env {
            LlvmpipeEnvAction::Set(count) => {
                std::env::set_var("LP_NUM_THREADS", count.to_string());
            }
            LlvmpipeEnvAction::Remove => std::env::remove_var("LP_NUM_THREADS"),
            LlvmpipeEnvAction::Keep => {}
        }
        #[cfg(all(target_os = "linux", target_env = "gnu"))]
        if let Some(count) = self.malloc_arena_max_count {
            const M_ARENA_MAX: libc::c_int = -8;
            // SAFETY: `mallopt` is a process-wide glibc tuning call. This runs at
            // the very top of `engine::run`, single-threaded and before Mesa or
            // any worker thread is started.
            let _ = unsafe { libc::mallopt(M_ARENA_MAX, libc::c_int::from(count)) };
        }
        #[cfg(not(all(target_os = "linux", target_env = "gnu")))]
        let _ = self.malloc_arena_max_count;
    }
}

/// Resolved graphics/tuning configuration for one engine run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GraphicsConfig {
    pub mode: GraphicsMode,
    pub fps: u16,
    pub viewport_width: i32,
    pub viewport_height: i32,
    pub target_width: i32,
    pub target_height: i32,
    pub skip_swaps: bool,
    pub draw_skip: DrawSkip,
    pub llvmpipe_threads: LlvmpipeThreads,
    pub malloc_arena_max: MallocArenaMax,
    pub draw_skip_explicit: bool,
    pub llvmpipe_threads_explicit: bool,
    pub malloc_arena_max_explicit: bool,
}

impl GraphicsConfig {
    /// Phase 1 defaults for a mode: minimal is `64x64` / swaps skipped /
    /// `1280x720` viewport; cpu-render is the full viewport / swaps performed.
    pub fn for_mode(mode: GraphicsMode) -> Self {
        let (viewport_width, viewport_height) = (DEFAULT_VIRTUAL_WIDTH, DEFAULT_VIRTUAL_HEIGHT);
        let (target_width, target_height) = match mode {
            GraphicsMode::Minimal => (MINIMAL_TARGET_SIZE, MINIMAL_TARGET_SIZE),
            GraphicsMode::CpuRender => (viewport_width, viewport_height),
        };
        Self {
            mode,
            fps: DEFAULT_FPS,
            viewport_width,
            viewport_height,
            target_width,
            target_height,
            skip_swaps: mode == GraphicsMode::Minimal,
            draw_skip: DrawSkip::default_for(mode),
            llvmpipe_threads: LlvmpipeThreads::default_for(mode),
            malloc_arena_max: MallocArenaMax::default_for(mode),
            draw_skip_explicit: false,
            llvmpipe_threads_explicit: false,
            malloc_arena_max_explicit: false,
        }
    }

    /// Resolve explicit CLI overrides against a mode's defaults.
    #[allow(clippy::too_many_arguments)]
    pub fn resolve(
        mode: GraphicsMode,
        fps: u16,
        viewport: (i32, i32),
        render_size: Option<(i32, i32)>,
        render_scale: Option<f64>,
        skip_swaps: Option<bool>,
        draw_skip: Option<DrawSkip>,
        llvmpipe_threads: Option<LlvmpipeThreads>,
        malloc_arena_max: Option<MallocArenaMax>,
    ) -> Result<Self, String> {
        if !(MIN_FPS..=MAX_FPS).contains(&fps) {
            return Err(format!(
                "--fps must be between {MIN_FPS} and {MAX_FPS}, got {fps}"
            ));
        }
        validate_dimensions("viewport", viewport)?;
        let (target_width, target_height) =
            resolve_render_target(mode, viewport, render_size, render_scale)?;
        Ok(Self {
            mode,
            fps,
            viewport_width: viewport.0,
            viewport_height: viewport.1,
            target_width,
            target_height,
            skip_swaps: skip_swaps.unwrap_or(mode == GraphicsMode::Minimal),
            draw_skip: draw_skip.unwrap_or_else(|| DrawSkip::default_for(mode)),
            llvmpipe_threads: llvmpipe_threads
                .unwrap_or_else(|| LlvmpipeThreads::default_for(mode)),
            malloc_arena_max: malloc_arena_max.unwrap_or_else(|| MallocArenaMax::default_for(mode)),
            draw_skip_explicit: draw_skip.is_some(),
            llvmpipe_threads_explicit: llvmpipe_threads.is_some(),
            malloc_arena_max_explicit: malloc_arena_max.is_some(),
        })
    }

    /// Resolve the effective Linux/Mesa/allocator settings for this config and
    /// apply them at process scope. Call this at the very top of
    /// `engine::run`, before `perf::start` or any other thread spawns.
    pub fn apply_process_tuning(&self) -> ProcessTuning {
        let lp_num_threads = std::env::var("LP_NUM_THREADS").ok();
        let malloc_arena_max = std::env::var("MALLOC_ARENA_MAX").ok();
        let tuning =
            self.resolve_process_tuning(lp_num_threads.as_deref(), malloc_arena_max.as_deref());
        tuning.apply();
        tuning
    }

    /// Pure environment-precedence resolver used by tests:
    /// - Explicit CLI values always win. Explicit `Count(n)` applies `n`;
    ///   explicit `Auto` clears `LP_NUM_THREADS` and resets `M_ARENA_MAX` to
    ///   `0` (glibc's automatic arena policy).
    /// - Omitted CLI respects an existing environment override. In `minimal`,
    ///   when no override exists, defaults apply (`LP_NUM_THREADS=1`,
    ///   `M_ARENA_MAX=2`); in `cpu-render`, the default is `auto`.
    pub fn resolve_process_tuning(
        &self,
        lp_num_threads: Option<&str>,
        malloc_arena_max_env: Option<&str>,
    ) -> ProcessTuning {
        let lp_env = env_override(lp_num_threads);
        let llvmpipe_env = if self.llvmpipe_threads_explicit {
            match self.llvmpipe_threads {
                LlvmpipeThreads::Auto => LlvmpipeEnvAction::Remove,
                LlvmpipeThreads::Count(count) => LlvmpipeEnvAction::Set(count),
            }
        } else if lp_env.is_some() {
            LlvmpipeEnvAction::Keep
        } else {
            match self.llvmpipe_threads {
                LlvmpipeThreads::Auto => LlvmpipeEnvAction::Keep,
                LlvmpipeThreads::Count(count) => LlvmpipeEnvAction::Set(count),
            }
        };
        let llvmpipe_label = match llvmpipe_env {
            LlvmpipeEnvAction::Set(count) => count.to_string(),
            LlvmpipeEnvAction::Remove => "auto".to_string(),
            LlvmpipeEnvAction::Keep => lp_env
                .map(sanitize_env_label)
                .unwrap_or_else(|| self.llvmpipe_threads.label()),
        };

        let malloc_env = env_override(malloc_arena_max_env);
        let malloc_arena_max_count = if self.malloc_arena_max_explicit {
            match self.malloc_arena_max {
                MallocArenaMax::Auto => Some(0),
                MallocArenaMax::Count(count) => Some(count),
            }
        } else if malloc_env.is_some() {
            None
        } else {
            match self.malloc_arena_max {
                MallocArenaMax::Auto => None,
                MallocArenaMax::Count(count) => Some(count),
            }
        };
        let malloc_arena_max_label = if self.malloc_arena_max_explicit {
            self.malloc_arena_max.label()
        } else {
            malloc_env
                .map(sanitize_env_label)
                .unwrap_or_else(|| self.malloc_arena_max.label())
        };

        ProcessTuning {
            llvmpipe_threads: llvmpipe_label,
            malloc_arena_max: malloc_arena_max_label,
            llvmpipe_env,
            malloc_arena_max_count,
        }
    }

    pub fn tuning_line(&self, process: &ProcessTuning, metrics_interval: u64) -> String {
        format!(
            "[tuning] graphics-mode={} fps={} viewport={}x{} render-target={}x{} skip-swaps={} skip-draws={} llvmpipe-threads={} malloc-arena-max={} metrics-interval={}s",
            mode_label(self.mode),
            self.fps,
            self.viewport_width,
            self.viewport_height,
            self.target_width,
            self.target_height,
            if self.skip_swaps { "on" } else { "off" },
            self.draw_skip.label(),
            process.llvmpipe_threads,
            process.malloc_arena_max,
            metrics_interval
        )
    }

    /// Log the resolved tuning configuration cleanly at startup.
    pub fn report(&self, process: &ProcessTuning, metrics_interval: u64) {
        println!("{}", self.tuning_line(process, metrics_interval));
        println!(
            "[graphics] mode: {} (llvmpipe CPU, {}x{} target, swaps {}, draws {}; virtual {}x{}, {} fps; cpu-render uses DISPLAY/WAYLAND_DISPLAY when set, otherwise offscreen)",
            mode_label(self.mode),
            self.target_width,
            self.target_height,
            if self.skip_swaps {
                "skipped"
            } else {
                "performed"
            },
            self.draw_skip.label(),
            self.viewport_width,
            self.viewport_height,
            self.fps
        );
    }
}

/// Resolve the render target from an explicit size or a viewport downscale.
pub fn resolve_render_target(
    mode: GraphicsMode,
    viewport: (i32, i32),
    render_size: Option<(i32, i32)>,
    render_scale: Option<f64>,
) -> Result<(i32, i32), String> {
    if render_size.is_some() && render_scale.is_some() {
        return Err("use either --render-size or --render-scale, not both".into());
    }
    if let Some(size) = render_size {
        validate_dimensions("render-size", size)?;
        return Ok(size);
    }
    if let Some(scale) = render_scale {
        if !scale.is_finite() || !(MIN_RENDER_SCALE..=MAX_RENDER_SCALE).contains(&scale) {
            return Err(format!(
                "--render-scale must be between {MIN_RENDER_SCALE} and {MAX_RENDER_SCALE}, got {scale}"
            ));
        }
        let width = ((viewport.0 as f64) * scale).round();
        let height = ((viewport.1 as f64) * scale).round();
        let width = (width as i32).clamp(MIN_DIMENSION, MAX_DIMENSION);
        let height = (height as i32).clamp(MIN_DIMENSION, MAX_DIMENSION);
        return Ok((width, height));
    }
    match mode {
        GraphicsMode::Minimal => Ok((MINIMAL_TARGET_SIZE, MINIMAL_TARGET_SIZE)),
        GraphicsMode::CpuRender => Ok(viewport),
    }
}

fn to_headless_mode(mode: GraphicsMode) -> HeadlessMode {
    match mode {
        GraphicsMode::Minimal => HeadlessMode::Minimal,
        GraphicsMode::CpuRender => HeadlessMode::CpuRender,
    }
}

fn to_headless_config(config: &GraphicsConfig) -> HeadlessConfig {
    let (draw_skip_mode, draw_skip_n) = config.draw_skip.native();
    HeadlessConfig {
        mode: to_headless_mode(config.mode),
        virtual_width: config.viewport_width,
        virtual_height: config.viewport_height,
        target_width: config.target_width,
        target_height: config.target_height,
        skip_swaps: config.skip_swaps,
        draw_skip_mode,
        draw_skip_n,
        target_fps: config.fps,
    }
}

/// Register the render-thread callback used by the SetMode/Screenshot control
/// path. This is process-global and must be called before the engine starts
/// swapping frames.
pub fn install_render_services() {
    crate::screenshot::install_render_callback();
}

static ACTIVE_GRAPHICS_CONFIG: Mutex<Option<GraphicsConfig>> = Mutex::new(None);
static DEFERRED_DRAW_SKIP: Mutex<Option<DrawSkip>> = Mutex::new(None);
static DEFERRED_DRAW_SKIP_ARMED: AtomicBool = AtomicBool::new(false);

fn take_deferred_draw_skip_if_ready(
    deferred: &Mutex<Option<DrawSkip>>,
    home_ready: u32,
    flags_failed: u32,
    home_interactive: bool,
) -> Option<DrawSkip> {
    if !startup_draw_skip_ready(home_ready, flags_failed, home_interactive) {
        return None;
    }
    deferred.lock().unwrap_or_else(|e| e.into_inner()).take()
}

/// Keep the native draw-skip off while a startup deferral is pending. If a
/// later configuration change targets a different non-Off policy, retarget the
/// deferral instead of applying it early; switching to Off clears the deferral.
fn defer_runtime_config(
    config: &GraphicsConfig,
    deferred: &mut Option<DrawSkip>,
) -> GraphicsConfig {
    let mut effective = *config;
    if let Some(pending) = *deferred {
        if effective.draw_skip != pending {
            *deferred = if effective.draw_skip == DrawSkip::Off {
                None
            } else {
                Some(effective.draw_skip)
            };
        }
    }
    if deferred.is_some() {
        effective.draw_skip = DrawSkip::Off;
    }
    effective
}

fn engage_deferred_draw_skip(
    deferred: &Mutex<Option<DrawSkip>>,
    active: &GraphicsConfig,
    home_ready: u32,
    flags_failed: u32,
    home_interactive: bool,
) -> Option<GraphicsConfig> {
    let draw_skip =
        take_deferred_draw_skip_if_ready(deferred, home_ready, flags_failed, home_interactive)?;
    let mut engaged = *active;
    engaged.draw_skip = draw_skip;
    Some(engaged)
}

/// Defer a non-Off draw-skip policy until the application shell is ready.
/// Passing [`DrawSkip::Off`] cancels any pending deferral.
pub fn set_deferred_draw_skip(draw_skip: DrawSkip) {
    let mut deferred = DEFERRED_DRAW_SKIP.lock().unwrap_or_else(|e| e.into_inner());
    if draw_skip == DrawSkip::Off {
        *deferred = None;
        DEFERRED_DRAW_SKIP_ARMED.store(false, Ordering::Release);
    } else {
        *deferred = Some(draw_skip);
        DEFERRED_DRAW_SKIP_ARMED.store(true, Ordering::Release);
    }
}

/// Engage a pending deferred draw-skip exactly once, as soon as startup reaches
/// the same readiness boundary as `game_launch::tick`. Uses the active graphics
/// config so a live `SetMode` before engagement keeps its mode, viewport,
/// target size, swap policy, and FPS.
pub fn tick_deferred_draw_skip() {
    if !DEFERRED_DRAW_SKIP_ARMED.load(Ordering::Acquire) {
        return;
    }
    let home_ready = tonic_linker_sys::game_activity::home_ready();
    let flags_failed = tonic_linker_sys::game_activity::flags_failed();
    let home_interactive = tonic_linker_sys::game_activity::home_interactive();
    if !startup_draw_skip_ready(home_ready, flags_failed, home_interactive) {
        return;
    }
    let mut active = ACTIVE_GRAPHICS_CONFIG
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let Some(active_config) = *active else {
        return;
    };
    let Some(engaged) = engage_deferred_draw_skip(
        &DEFERRED_DRAW_SKIP,
        &active_config,
        home_ready,
        flags_failed,
        home_interactive,
    ) else {
        return;
    };
    DEFERRED_DRAW_SKIP_ARMED.store(false, Ordering::Release);
    let draw_skip = engaged.draw_skip;
    match headless::apply_runtime_config(to_headless_config(&engaged)) {
        Ok(()) => {
            *active = Some(engaged);
            println!(
                "[graphics] draw-skip engaged: {} (home_ready={} flags_failed={})",
                draw_skip.label(),
                home_ready,
                flags_failed
            );
        }
        Err(e) => println!("[graphics] draw-skip engage failed: {e}"),
    }
}

pub fn apply_runtime_config(config: &GraphicsConfig) -> Result<(), String> {
    let mut active = ACTIVE_GRAPHICS_CONFIG
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let mut deferred = DEFERRED_DRAW_SKIP.lock().unwrap_or_else(|e| e.into_inner());
    let effective = defer_runtime_config(config, &mut deferred);
    DEFERRED_DRAW_SKIP_ARMED.store(deferred.is_some(), Ordering::Release);
    let result = headless::apply_runtime_config(to_headless_config(&effective));
    if result.is_ok() {
        *active = Some(effective);
    }
    result
}

/// Configure the process-wide adapter from an already-resolved config. Used
/// after the startup probe drops its temporary context.
pub fn configure_config(config: &GraphicsConfig) -> Result<(), String> {
    let result = headless::configure(to_headless_config(config));
    if result.is_ok() {
        *ACTIVE_GRAPHICS_CONFIG
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(*config);
    }
    *DEFERRED_DRAW_SKIP.lock().unwrap_or_else(|e| e.into_inner()) = None;
    DEFERRED_DRAW_SKIP_ARMED.store(false, Ordering::Release);
    result
}

pub fn current_mode() -> GraphicsMode {
    match headless::current_mode() {
        HeadlessMode::Minimal => GraphicsMode::Minimal,
        HeadlessMode::CpuRender => GraphicsMode::CpuRender,
    }
}

pub fn current_target_size() -> (i32, i32) {
    headless::current_target_dimensions()
}

pub fn current_swap_counts() -> (u64, u64, u64) {
    headless::current_swap_counts()
}

pub fn current_draw_counts() -> (u64, u64, u64) {
    headless::current_draw_counts()
}

pub fn window_backend() -> i32 {
    headless::window_backend()
}

pub fn window_dimensions() -> (i32, i32) {
    headless::window_dimensions()
}

pub fn window_x11_id() -> u64 {
    headless::window_x11_id()
}

pub fn configure_default(mode: GraphicsMode) -> Result<(), String> {
    let config = GraphicsConfig::for_mode(mode);
    configure_config(&config)
}

pub fn software_env_forced() -> bool {
    tonic_linker_sys::headless::software_env_forced()
}

/// An initialized offscreen GLES3 context backed by the CPU-only EGL shim.
pub struct HeadlessGraphics {
    inner: HeadlessEgl,
    mode: GraphicsMode,
}

impl HeadlessGraphics {
    pub fn start(mode: GraphicsMode) -> Result<Self, String> {
        Self::start_with_config(&GraphicsConfig::for_mode(mode))
    }

    /// Back-compat helper: the supplied width/height are the virtual viewport.
    pub fn start_with_size(mode: GraphicsMode, width: i32, height: i32) -> Result<Self, String> {
        let mut config = GraphicsConfig::for_mode(mode);
        config.viewport_width = width;
        config.viewport_height = height;
        config.target_width = match mode {
            GraphicsMode::Minimal => MINIMAL_TARGET_SIZE,
            GraphicsMode::CpuRender => width,
        };
        config.target_height = match mode {
            GraphicsMode::Minimal => MINIMAL_TARGET_SIZE,
            GraphicsMode::CpuRender => height,
        };
        Self::start_with_config(&config)
    }

    pub fn start_with_config(config: &GraphicsConfig) -> Result<Self, String> {
        let inner = HeadlessEgl::start_with_config(to_headless_config(config))?;
        Ok(Self {
            inner,
            mode: config.mode,
        })
    }

    /// Like [`start_with_config`], but with a non-null native window token so
    /// cpu-render can create a real X11/Wayland window when a display is
    /// available. Used by the X11 integration tests to exercise the same path
    /// the engine takes with its virtual `ANativeWindow*`.
    pub fn start_with_config_and_window(
        config: &GraphicsConfig,
        native_window: usize,
    ) -> Result<Self, String> {
        let inner =
            HeadlessEgl::start_with_config_and_window(to_headless_config(config), native_window)?;
        Ok(Self {
            inner,
            mode: config.mode,
        })
    }

    pub fn mode(&self) -> GraphicsMode {
        self.mode
    }

    pub fn stats(&self) -> HeadlessEglStats {
        self.inner.stats()
    }

    pub fn virtual_size(&self) -> (i32, i32) {
        self.inner.virtual_dimensions()
    }

    pub fn target_size(&self) -> (i32, i32) {
        let stats = self.inner.stats();
        (stats.target_width, stats.target_height)
    }

    pub fn query_surface_size(&self) -> Result<(i32, i32), String> {
        self.inner.query_surface_size()
    }

    pub fn renderer(&self) -> Result<String, String> {
        self.inner.renderer()
    }

    pub fn version(&self) -> Result<String, String> {
        self.inner.version()
    }

    pub fn vendor(&self) -> Result<String, String> {
        self.inner.vendor()
    }

    pub fn clear_rgba(&self, rgba: [u8; 4]) -> Result<(), String> {
        self.inner.clear_rgba(rgba)
    }

    pub fn swap_buffers(&self) -> Result<(), String> {
        self.inner.swap_buffers()
    }

    pub fn read_frame_rgba(&self) -> Result<HeadlessFrame, String> {
        self.inner.read_frame_rgba()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_two_headless_modes_and_refuses_others() {
        assert_eq!(parse_mode("minimal"), Some(GraphicsMode::Minimal));
        assert_eq!(parse_mode("CPU-RENDER"), Some(GraphicsMode::CpuRender));
        assert_eq!(parse_mode("cpu_render"), Some(GraphicsMode::CpuRender));
        assert_eq!(parse_mode("vulkan"), None);
        assert_eq!(parse_mode(""), None);
    }

    #[test]
    fn parses_and_bounds_checks_dimensions() {
        assert_eq!(parse_dimensions("1280x720").unwrap(), (1280, 720));
        assert_eq!(parse_dimensions(" 64X64 ").unwrap(), (64, 64));
        for bad in [
            "",
            "1280",
            "1280x",
            "x720",
            "0x720",
            "1280x0",
            "-1x720",
            "1280x-1",
            "1280xabc",
            "16385x720",
            "1280x16385",
            "1280x720x2",
        ] {
            assert!(parse_dimensions(bad).is_err(), "{bad:?} must be refused");
        }
        assert_eq!(
            parse_dimensions(&format!("{MAX_DIMENSION}x{MAX_DIMENSION}")).unwrap(),
            (MAX_DIMENSION, MAX_DIMENSION)
        );
    }

    #[test]
    fn parses_draw_skip_modes_and_aliases() {
        assert_eq!(DrawSkip::parse_skip_draws("off"), Some(DrawSkip::Off));
        assert_eq!(DrawSkip::parse_skip_draws("ALL"), Some(DrawSkip::All));
        assert_eq!(
            DrawSkip::parse_skip_draws("every-3"),
            Some(DrawSkip::EveryN(3))
        );
        assert_eq!(DrawSkip::parse_skip_draws("every-1"), Some(DrawSkip::Off));
        assert_eq!(DrawSkip::parse_skip_draws("every-0"), None);
        assert_eq!(DrawSkip::parse_skip_draws("3"), None);
        assert_eq!(DrawSkip::parse_draw_skip("1"), Some(DrawSkip::Off));
        assert_eq!(DrawSkip::parse_draw_skip("4"), Some(DrawSkip::EveryN(4)));
        assert_eq!(DrawSkip::parse_draw_skip("0"), None);
        assert_eq!(DrawSkip::parse_draw_skip("abc"), None);
        assert_eq!(DrawSkip::EveryN(3).label(), "every-3");
        assert_eq!(DrawSkip::Off.native(), (DRAW_SKIP_OFF, 1));
        assert_eq!(DrawSkip::All.native(), (DRAW_SKIP_ALL, 1));
        assert_eq!(DrawSkip::EveryN(3).native(), (DRAW_SKIP_EVERY_N, 3));
    }

    #[test]
    fn draw_skip_counts_are_bounded_to_the_native_int_range() {
        let max = DrawSkip::MAX_DRAW_SKIP;
        assert_eq!(max, i32::MAX as u32);
        assert_eq!(
            DrawSkip::parse_draw_skip(&max.to_string()),
            Some(DrawSkip::EveryN(i32::MAX as u32))
        );
        assert_eq!(
            DrawSkip::parse_skip_draws(&format!("every-{max}")),
            Some(DrawSkip::EveryN(i32::MAX as u32))
        );
        assert_eq!(
            DrawSkip::EveryN(max).native(),
            (DRAW_SKIP_EVERY_N, i32::MAX)
        );

        let overflow = (i32::MAX as u32) + 1;
        assert_eq!(DrawSkip::parse_draw_skip(&overflow.to_string()), None);
        assert_eq!(DrawSkip::parse_draw_skip("3000000000"), None);
        assert_eq!(
            DrawSkip::parse_skip_draws(&format!("every-{overflow}")),
            None
        );
        assert_eq!(DrawSkip::parse_skip_draws("every-3000000000"), None);
        // Defensively saturated if constructed directly outside the parser.
        assert_eq!(
            DrawSkip::EveryN(u32::MAX).native(),
            (DRAW_SKIP_EVERY_N, i32::MAX)
        );
    }

    #[test]
    fn startup_draw_skip_waits_for_the_second_shell_or_an_interactive_clean_home() {
        // home_ready < 2 with flags_failed > 0 stays deferred even if an
        // earlier shell reported HOME_PAGE_INTERACTIVE.
        assert!(!startup_draw_skip_ready(0, 1, false));
        assert!(!startup_draw_skip_ready(1, 1, false));
        assert!(!startup_draw_skip_ready(1, 1, true));
        // The late retry's second app shell reaches home_ready >= 2.
        assert!(startup_draw_skip_ready(2, 1, false));
        assert!(startup_draw_skip_ready(2, 1, true));
        assert!(startup_draw_skip_ready(3, 0, false));
        // With no flag failure, the first interactive home is ready.
        assert!(startup_draw_skip_ready(0, 0, true));
        assert!(startup_draw_skip_ready(1, 0, true));
        assert!(!startup_draw_skip_ready(0, 0, false));
        assert!(!startup_draw_skip_ready(1, 0, false));
    }

    #[test]
    fn deferred_draw_skip_engages_once_when_startup_is_ready() {
        let deferred = std::sync::Mutex::new(Some(DrawSkip::All));
        let mut active = GraphicsConfig::for_mode(GraphicsMode::Minimal);
        active.fps = 7;
        active.target_width = 160;
        active.target_height = 90;
        active.skip_swaps = false;
        assert_eq!(
            engage_deferred_draw_skip(&deferred, &active, 1, 1, true),
            None,
            "home_ready < 2 with flags_failed > 0 must stay deferred"
        );
        assert_eq!(*deferred.lock().unwrap(), Some(DrawSkip::All));
        let engaged = engage_deferred_draw_skip(&deferred, &active, 2, 1, false)
            .expect("home_ready >= 2 must engage");
        assert_eq!(engaged.draw_skip, DrawSkip::All);
        // The active (possibly SetMode-updated) config is preserved.
        assert_eq!(engaged.fps, 7);
        assert_eq!((engaged.target_width, engaged.target_height), (160, 90));
        assert!(!engaged.skip_swaps);
        assert_eq!(
            engage_deferred_draw_skip(&deferred, &active, 2, 1, false),
            None,
            "engagement must be one-shot"
        );
        let clean = std::sync::Mutex::new(Some(DrawSkip::EveryN(2)));
        let engaged = engage_deferred_draw_skip(&clean, &active, 0, 0, true)
            .expect("flags_failed == 0 && home_interactive must engage");
        assert_eq!(engaged.draw_skip, DrawSkip::EveryN(2));
    }

    #[test]
    fn deferred_draw_skip_masks_native_policy_and_follows_setmode() {
        let mut active = GraphicsConfig::for_mode(GraphicsMode::Minimal);
        active.draw_skip = DrawSkip::All;
        active.draw_skip_explicit = true;
        let mut pending = Some(DrawSkip::All);
        let masked = defer_runtime_config(&active, &mut pending);
        assert_eq!(masked.draw_skip, DrawSkip::Off);
        assert_eq!(pending, Some(DrawSkip::All));
        // A SetMode-driven change retargets the pending policy without
        // applying it early.
        active.draw_skip = DrawSkip::EveryN(3);
        let retargeted = defer_runtime_config(&active, &mut pending);
        assert_eq!(retargeted.draw_skip, DrawSkip::Off);
        assert_eq!(pending, Some(DrawSkip::EveryN(3)));
        // Explicitly switching the policy to Off clears the deferral.
        active.draw_skip = DrawSkip::Off;
        let cleared = defer_runtime_config(&active, &mut pending);
        assert_eq!(cleared.draw_skip, DrawSkip::Off);
        assert_eq!(pending, None);
        // With no pending deferral the requested policy applies directly.
        active.draw_skip = DrawSkip::All;
        let applied = defer_runtime_config(&active, &mut pending);
        assert_eq!(applied.draw_skip, DrawSkip::All);
    }

    #[test]
    fn mode_defaults_match_phase_one() {
        let minimal = GraphicsConfig::for_mode(GraphicsMode::Minimal);
        assert_eq!(
            (minimal.viewport_width, minimal.viewport_height),
            (1280, 720)
        );
        assert_eq!((minimal.target_width, minimal.target_height), (64, 64));
        assert!(minimal.skip_swaps);
        assert_eq!(minimal.fps, 5);
        assert_eq!(minimal.draw_skip, DrawSkip::Off);
        assert!(!minimal.draw_skip_explicit);
        assert_eq!(minimal.llvmpipe_threads, LlvmpipeThreads::Count(1));
        assert_eq!(minimal.malloc_arena_max, MallocArenaMax::Count(2));
        assert!(!minimal.llvmpipe_threads_explicit);
        assert!(!minimal.malloc_arena_max_explicit);

        let render = GraphicsConfig::for_mode(GraphicsMode::CpuRender);
        assert_eq!((render.viewport_width, render.viewport_height), (1280, 720));
        assert_eq!((render.target_width, render.target_height), (1280, 720));
        assert!(!render.skip_swaps);
        assert_eq!(render.draw_skip, DrawSkip::Off);
        assert!(!render.draw_skip_explicit);
        assert_eq!(render.llvmpipe_threads, LlvmpipeThreads::Auto);
        assert_eq!(render.malloc_arena_max, MallocArenaMax::Auto);
        assert!(!render.llvmpipe_threads_explicit);
        assert!(!render.malloc_arena_max_explicit);
    }

    #[test]
    fn parsing_and_bounds_cover_linux_knobs() {
        assert_eq!(LlvmpipeThreads::parse("auto"), Some(LlvmpipeThreads::Auto));
        assert_eq!(
            LlvmpipeThreads::parse(" AUTO "),
            Some(LlvmpipeThreads::Auto)
        );
        assert_eq!(LlvmpipeThreads::parse("1"), Some(LlvmpipeThreads::Count(1)));
        assert_eq!(
            LlvmpipeThreads::parse("64"),
            Some(LlvmpipeThreads::Count(64))
        );
        for bad in ["0", "65", "-1", "", "many", "1.5"] {
            assert_eq!(LlvmpipeThreads::parse(bad), None, "{bad:?}");
        }
        assert_eq!(MallocArenaMax::parse("auto"), Some(MallocArenaMax::Auto));
        assert_eq!(MallocArenaMax::parse("1"), Some(MallocArenaMax::Count(1)));
        assert_eq!(MallocArenaMax::parse("64"), Some(MallocArenaMax::Count(64)));
        for bad in ["0", "65", "-1", "", "many", "1.5"] {
            assert_eq!(MallocArenaMax::parse(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn render_size_and_scale_override_the_mode_default() {
        let viewport = (1280, 720);
        assert_eq!(
            resolve_render_target(GraphicsMode::Minimal, viewport, None, None).unwrap(),
            (64, 64)
        );
        assert_eq!(
            resolve_render_target(GraphicsMode::CpuRender, viewport, None, None).unwrap(),
            (1280, 720)
        );
        assert_eq!(
            resolve_render_target(GraphicsMode::CpuRender, viewport, Some((320, 180)), None)
                .unwrap(),
            (320, 180)
        );
        assert_eq!(
            resolve_render_target(GraphicsMode::Minimal, viewport, None, Some(0.5)).unwrap(),
            (640, 360)
        );
        assert_eq!(
            resolve_render_target(GraphicsMode::CpuRender, (800, 600), None, Some(0.05)).unwrap(),
            (40, 30)
        );
        assert_eq!(
            resolve_render_target(GraphicsMode::CpuRender, (3, 3), None, Some(0.05)).unwrap(),
            (1, 1)
        );
        assert!(resolve_render_target(
            GraphicsMode::CpuRender,
            viewport,
            Some((64, 64)),
            Some(0.5)
        )
        .is_err());
        for bad in [0.04, 1.01, f64::NAN, f64::INFINITY] {
            assert!(
                resolve_render_target(GraphicsMode::CpuRender, viewport, None, Some(bad)).is_err(),
                "{bad}"
            );
        }
    }

    #[test]
    fn resolution_keeps_mode_defaults_and_applies_overrides() {
        let default = GraphicsConfig::resolve(
            GraphicsMode::Minimal,
            5,
            (1280, 720),
            None,
            None,
            None,
            None,
            None,
            None,
        )
        .unwrap();
        assert_eq!(default, GraphicsConfig::for_mode(GraphicsMode::Minimal));

        let custom = GraphicsConfig::resolve(
            GraphicsMode::CpuRender,
            12,
            (1024, 576),
            None,
            Some(0.5),
            Some(true),
            Some(DrawSkip::EveryN(3)),
            Some(LlvmpipeThreads::Count(4)),
            Some(MallocArenaMax::Count(6)),
        )
        .unwrap();
        assert_eq!(custom.viewport_width, 1024);
        assert_eq!(custom.viewport_height, 576);
        assert_eq!((custom.target_width, custom.target_height), (512, 288));
        assert!(custom.skip_swaps);
        assert_eq!(custom.fps, 12);
        assert_eq!(custom.draw_skip, DrawSkip::EveryN(3));
        assert!(custom.draw_skip_explicit);
        assert_eq!(custom.llvmpipe_threads, LlvmpipeThreads::Count(4));
        assert_eq!(custom.malloc_arena_max, MallocArenaMax::Count(6));
        assert!(custom.llvmpipe_threads_explicit);
        assert!(custom.malloc_arena_max_explicit);

        let explicit_auto = GraphicsConfig::resolve(
            GraphicsMode::Minimal,
            5,
            (1280, 720),
            None,
            None,
            None,
            None,
            Some(LlvmpipeThreads::Auto),
            Some(MallocArenaMax::Auto),
        )
        .unwrap();
        assert_eq!(explicit_auto.llvmpipe_threads, LlvmpipeThreads::Auto);
        assert_eq!(explicit_auto.malloc_arena_max, MallocArenaMax::Auto);
        assert!(explicit_auto.llvmpipe_threads_explicit);
        assert!(explicit_auto.malloc_arena_max_explicit);

        for bad in [0, 241] {
            assert!(GraphicsConfig::resolve(
                GraphicsMode::Minimal,
                bad,
                (1280, 720),
                None,
                None,
                None,
                None,
                None,
                None,
            )
            .is_err());
        }
        assert!(GraphicsConfig::resolve(
            GraphicsMode::Minimal,
            5,
            (0, 720),
            None,
            None,
            None,
            None,
            None,
            None,
        )
        .is_err());
    }

    #[test]
    fn draw_skip_defaults_are_mode_aware_and_explicit_overrides_stick() {
        assert_eq!(DrawSkip::default_for(GraphicsMode::Minimal), DrawSkip::Off);
        assert_eq!(
            DrawSkip::default_for(GraphicsMode::CpuRender),
            DrawSkip::Off
        );
        let minimal = GraphicsConfig::for_mode(GraphicsMode::Minimal);
        assert_eq!(minimal.draw_skip, DrawSkip::Off);
        assert!(!minimal.draw_skip_explicit);
        let render = GraphicsConfig::for_mode(GraphicsMode::CpuRender);
        assert_eq!(render.draw_skip, DrawSkip::Off);
        assert!(!render.draw_skip_explicit);

        let minimal_override = GraphicsConfig::resolve(
            GraphicsMode::Minimal,
            5,
            (1280, 720),
            None,
            None,
            None,
            Some(DrawSkip::EveryN(4)),
            None,
            None,
        )
        .unwrap();
        assert_eq!(minimal_override.draw_skip, DrawSkip::EveryN(4));
        assert!(minimal_override.draw_skip_explicit);

        let render_override = GraphicsConfig::resolve(
            GraphicsMode::CpuRender,
            5,
            (1280, 720),
            None,
            None,
            None,
            Some(DrawSkip::All),
            None,
            None,
        )
        .unwrap();
        assert_eq!(render_override.draw_skip, DrawSkip::All);
        assert!(render_override.draw_skip_explicit);
    }

    #[test]
    fn process_tuning_defaults_are_mode_aware() {
        let minimal =
            GraphicsConfig::for_mode(GraphicsMode::Minimal).resolve_process_tuning(None, None);
        assert_eq!(minimal.llvmpipe_threads, "1");
        assert_eq!(minimal.malloc_arena_max, "2");
        assert_eq!(minimal.llvmpipe_env, LlvmpipeEnvAction::Set(1));
        assert_eq!(minimal.malloc_arena_max_count, Some(2));

        let render =
            GraphicsConfig::for_mode(GraphicsMode::CpuRender).resolve_process_tuning(None, None);
        assert_eq!(render.llvmpipe_threads, "auto");
        assert_eq!(render.malloc_arena_max, "auto");
        assert_eq!(render.llvmpipe_env, LlvmpipeEnvAction::Keep);
        assert_eq!(render.malloc_arena_max_count, None);
    }

    #[test]
    fn explicit_knobs_override_env_and_explicit_auto_clears_llvmpipe_env() {
        let minimal = GraphicsConfig::resolve(
            GraphicsMode::Minimal,
            5,
            (1280, 720),
            None,
            None,
            None,
            None,
            Some(LlvmpipeThreads::Count(4)),
            Some(MallocArenaMax::Count(6)),
        )
        .unwrap();
        let tuning = minimal.resolve_process_tuning(Some("8"), Some("8"));
        assert_eq!(tuning.llvmpipe_threads, "4");
        assert_eq!(tuning.llvmpipe_env, LlvmpipeEnvAction::Set(4));
        assert_eq!(tuning.malloc_arena_max, "6");
        assert_eq!(tuning.malloc_arena_max_count, Some(6));

        let render_count = GraphicsConfig::resolve(
            GraphicsMode::CpuRender,
            5,
            (1280, 720),
            None,
            None,
            None,
            None,
            Some(LlvmpipeThreads::Count(5)),
            Some(MallocArenaMax::Count(3)),
        )
        .unwrap();
        let tuning = render_count.resolve_process_tuning(Some("8"), Some("8"));
        assert_eq!(tuning.llvmpipe_threads, "5");
        assert_eq!(tuning.llvmpipe_env, LlvmpipeEnvAction::Set(5));
        assert_eq!(tuning.malloc_arena_max, "3");
        assert_eq!(tuning.malloc_arena_max_count, Some(3));

        let render = GraphicsConfig::resolve(
            GraphicsMode::CpuRender,
            5,
            (1280, 720),
            None,
            None,
            None,
            None,
            Some(LlvmpipeThreads::Auto),
            Some(MallocArenaMax::Auto),
        )
        .unwrap();
        let tuning = render.resolve_process_tuning(Some("8"), Some("8"));
        assert_eq!(tuning.llvmpipe_threads, "auto");
        assert_eq!(tuning.llvmpipe_env, LlvmpipeEnvAction::Remove);
        assert_eq!(tuning.malloc_arena_max, "auto");
        assert_eq!(tuning.malloc_arena_max_count, Some(0));
    }

    #[test]
    fn omitted_knobs_respect_existing_environment_overrides() {
        let tuning = GraphicsConfig::for_mode(GraphicsMode::Minimal)
            .resolve_process_tuning(Some("4"), Some("3"));
        assert_eq!(tuning.llvmpipe_threads, "4");
        assert_eq!(tuning.llvmpipe_env, LlvmpipeEnvAction::Keep);
        assert_eq!(tuning.malloc_arena_max, "3");
        assert_eq!(tuning.malloc_arena_max_count, None);

        let tuning = GraphicsConfig::for_mode(GraphicsMode::CpuRender)
            .resolve_process_tuning(Some("5"), Some(" 6 "));
        assert_eq!(tuning.llvmpipe_threads, "5");
        assert_eq!(tuning.llvmpipe_env, LlvmpipeEnvAction::Keep);
        assert_eq!(tuning.malloc_arena_max, "6");
        assert_eq!(tuning.malloc_arena_max_count, None);

        let tuning = GraphicsConfig::for_mode(GraphicsMode::Minimal)
            .resolve_process_tuning(Some("  "), Some(""));
        assert_eq!(tuning.llvmpipe_threads, "1");
        assert_eq!(tuning.llvmpipe_env, LlvmpipeEnvAction::Set(1));
        assert_eq!(tuning.malloc_arena_max, "2");
        assert_eq!(tuning.malloc_arena_max_count, Some(2));
    }

    #[test]
    fn tuning_line_names_every_resolved_lever() {
        let config = GraphicsConfig::resolve(
            GraphicsMode::Minimal,
            5,
            (1280, 720),
            Some((160, 90)),
            None,
            Some(false),
            Some(DrawSkip::EveryN(2)),
            Some(LlvmpipeThreads::Count(3)),
            Some(MallocArenaMax::Count(4)),
        )
        .unwrap();
        let process = config.resolve_process_tuning(None, None);
        let line = config.tuning_line(&process, 30);
        for needle in [
            "[tuning]",
            "graphics-mode=minimal",
            "fps=5",
            "viewport=1280x720",
            "render-target=160x90",
            "skip-swaps=off",
            "skip-draws=every-2",
            "llvmpipe-threads=3",
            "malloc-arena-max=4",
            "metrics-interval=30s",
        ] {
            assert!(line.contains(needle), "missing {needle:?} in {line}");
        }
        assert!(!line.contains("flags-preset="), "{line}");
        let minimal_config = GraphicsConfig::for_mode(GraphicsMode::Minimal);
        let minimal = minimal_config.resolve_process_tuning(None, None);
        let line = minimal_config.tuning_line(&minimal, 0);
        assert!(line.contains("llvmpipe-threads=1"), "{line}");
        assert!(line.contains("malloc-arena-max=2"), "{line}");
    }

    #[test]
    fn inherited_env_labels_are_sanitized_for_the_tuning_line() {
        let config = GraphicsConfig::for_mode(GraphicsMode::Minimal);
        let tuning = config
            .resolve_process_tuning(Some(" 4 \n\tbad value\r\x1b "), Some(" 9 \nother\tvalue "));
        assert!(tuning.llvmpipe_threads.starts_with("4"));
        assert!(tuning.malloc_arena_max.starts_with("9"));
        for label in [&tuning.llvmpipe_threads, &tuning.malloc_arena_max] {
            assert!(
                label
                    .chars()
                    .all(|ch| !ch.is_whitespace() && !ch.is_control()),
                "{label:?}"
            );
            assert!(label.chars().count() <= 32, "{label:?}");
        }

        let line = config.tuning_line(&tuning, 30);
        assert_eq!(line.lines().count(), 1);
        assert!(!line.contains('\n') && !line.contains('\r'));
        assert!(!line.chars().any(|ch| ch.is_control()));
        assert!(line.contains("llvmpipe-threads=4"), "{line}");
        assert!(line.contains("malloc-arena-max=9"), "{line}");

        let long = "x".repeat(64);
        let tuning = config.resolve_process_tuning(Some(&long), Some(&long));
        assert_eq!(tuning.llvmpipe_threads.chars().count(), 32);
        assert_eq!(tuning.malloc_arena_max.chars().count(), 32);
    }
}
