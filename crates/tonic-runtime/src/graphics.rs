//! Safe Rust wrapper around the Phase 1A headless EGL/GLES3 adapter and the
//! Phase 2 CPU tuning configuration.
//!
//! Defaults keep Phase 1's behavior: `minimal` uses a `64x64` render target,
//! skips `eglSwapBuffers`, paces at `5` FPS and reports a `1280x720` virtual
//! viewport. Every lever is overridable from the CLI and logged at startup as a
//! single resolved `[tuning]` line.

use tonic_core::fflags::FlagsPreset;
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
/// the rest, so the first render step always draws even when opting in. The
/// default is `Off` so the post-gate render step is never starved.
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
            draw_skip: DrawSkip::Off,
        }
    }

    /// Resolve explicit CLI overrides against a mode's defaults.
    pub fn resolve(
        mode: GraphicsMode,
        fps: u16,
        viewport: (i32, i32),
        render_size: Option<(i32, i32)>,
        render_scale: Option<f64>,
        skip_swaps: Option<bool>,
        draw_skip: DrawSkip,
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
            draw_skip,
        })
    }

    pub fn tuning_line(&self, preset: FlagsPreset, metrics_interval: u64) -> String {
        format!(
            "[tuning] graphics-mode={} fps={} viewport={}x{} render-target={}x{} skip-swaps={} skip-draws={} flags-preset={} metrics-interval={}s",
            mode_label(self.mode),
            self.fps,
            self.viewport_width,
            self.viewport_height,
            self.target_width,
            self.target_height,
            if self.skip_swaps { "on" } else { "off" },
            self.draw_skip.label(),
            preset.label(),
            metrics_interval
        )
    }

    /// Log the resolved tuning configuration cleanly at startup.
    pub fn report(&self, preset: FlagsPreset, metrics_interval: u64) {
        println!("{}", self.tuning_line(preset, metrics_interval));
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

pub fn apply_runtime_config(config: &GraphicsConfig) -> Result<(), String> {
    headless::apply_runtime_config(to_headless_config(config))
}

/// Configure the process-wide adapter from an already-resolved config. Used
/// after the startup probe drops its temporary context.
pub fn configure_config(config: &GraphicsConfig) -> Result<(), String> {
    headless::configure(to_headless_config(config))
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
    headless::configure(to_headless_config(&config))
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

        let render = GraphicsConfig::for_mode(GraphicsMode::CpuRender);
        assert_eq!((render.viewport_width, render.viewport_height), (1280, 720));
        assert_eq!((render.target_width, render.target_height), (1280, 720));
        assert!(!render.skip_swaps);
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
            DrawSkip::Off,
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
            DrawSkip::EveryN(3),
        )
        .unwrap();
        assert_eq!(custom.viewport_width, 1024);
        assert_eq!(custom.viewport_height, 576);
        assert_eq!((custom.target_width, custom.target_height), (512, 288));
        assert!(custom.skip_swaps);
        assert_eq!(custom.fps, 12);
        assert_eq!(custom.draw_skip, DrawSkip::EveryN(3));

        for bad in [0, 241] {
            assert!(GraphicsConfig::resolve(
                GraphicsMode::Minimal,
                bad,
                (1280, 720),
                None,
                None,
                None,
                DrawSkip::Off,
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
            DrawSkip::Off,
        )
        .is_err());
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
            DrawSkip::EveryN(2),
        )
        .unwrap();
        let line = config.tuning_line(FlagsPreset::LowDetail, 30);
        for needle in [
            "[tuning]",
            "graphics-mode=minimal",
            "fps=5",
            "viewport=1280x720",
            "render-target=160x90",
            "skip-swaps=off",
            "skip-draws=every-2",
            "flags-preset=low-detail",
            "metrics-interval=30s",
        ] {
            assert!(line.contains(needle), "missing {needle:?} in {line}");
        }
    }
}
