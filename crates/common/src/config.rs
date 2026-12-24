//! User configuration (`~/.config/rmux/config.toml`) and keybinding definitions.

use std::io::ErrorKind;
use std::path::Path;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::paths::resolve_config_path;

/// Default scrollback lines per pane (~15-25 MB RAM per pane when full at 120 columns).
pub const DEFAULT_SCROLLBACK_LINES: usize = 5_000;
/// Minimum allowed scrollback lines per pane.
pub const MIN_SCROLLBACK_LINES: usize = 500;
/// Maximum allowed scrollback lines per pane.
pub const MAX_SCROLLBACK_LINES: usize = 50_000;

/// Default render target frames per second.
pub const DEFAULT_FPS: u16 = 30;
/// Minimum allowed frames per second.
pub const MIN_FPS: u16 = 10;
/// Maximum allowed frames per second.
pub const MAX_FPS: u16 = 60;

/// Errors that can occur when loading or parsing `AppConfig`.
#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("failed to read config file: {0}")]
    Io(#[from] std::io::Error),
    #[error("failed to parse config TOML: {0}")]
    Parse(#[from] toml::de::Error),
}

/// Terminal color capability mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemeMode {
    #[default]
    Auto,
    TrueColor,
    Color256,
    MinimalAscii,
}

/// UI icon rendering mode (prevents missing-glyph boxes `□` over SSH without Nerd Fonts).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IconMode {
    #[default]
    Auto,
    NerdFont,
    Unicode,
    Ascii,
}

/// Configurable keybindings for `rmux`.
///
/// Supports 1-step `Alt+<key>` defaults as well as an optional fallback `prefix`
/// (such as `"ctrl+b"`) for macOS Option-key users, web SSH consoles, or avoiding
/// conflicts like `Alt+D` in readline/browsers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct KeybindingsConfig {
    /// Optional tmux-style prefix key (e.g. `"ctrl+b"`). `None` uses direct 1-step bindings only.
    pub prefix: Option<String>,
    pub new_window: String,
    pub split_vertical: String,
    pub split_horizontal: String,
    pub close_pane: String,
    pub detach: String,
    pub rename_window: String,
    pub session_picker: String,
    pub toggle_mouse: String,
    pub zoom_pane: String,
    pub focus_left: String,
    pub focus_right: String,
    pub focus_up: String,
    pub focus_down: String,
    pub resize_left: String,
    pub resize_right: String,
    pub resize_up: String,
    pub resize_down: String,
    pub scroll_up: String,
    pub scroll_down: String,
}

impl Default for KeybindingsConfig {
    fn default() -> Self {
        Self {
            prefix: Some("ctrl+b".to_string()),
            new_window: "t".to_string(),
            split_vertical: "v".to_string(),
            split_horizontal: "h".to_string(),
            close_pane: "c".to_string(),
            detach: "d".to_string(),
            rename_window: "r".to_string(),
            session_picker: "p".to_string(),
            toggle_mouse: "m".to_string(),
            zoom_pane: "z".to_string(),
            focus_left: "left".to_string(),
            focus_right: "right".to_string(),
            focus_up: "up".to_string(),
            focus_down: "down".to_string(),
            resize_left: "shift+left".to_string(),
            resize_right: "shift+right".to_string(),
            resize_up: "shift+up".to_string(),
            resize_down: "shift+down".to_string(),
            scroll_up: "shift+pageup".to_string(),
            scroll_down: "shift+pagedown".to_string(),
        }
    }
}

/// Top-level `rmux` application configuration (`~/.config/rmux/config.toml`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    /// Maximum scrollback lines retained per pane (default: `5000`, clamped to `500..=50_000`).
    ///
    /// **RAM note:** Each terminal cell uses ~24-40 bytes, so `5000` full lines at 120 columns
    /// consume roughly 15-25 MB of RAM per pane. Setting this near `50_000` on a small VPS
    /// (512 MB - 1 GB RAM) can cause high memory usage.
    pub scrollback_lines: usize,

    /// Target UI redraw rate in frames per second (default: `30`, clamped to `10..=60`).
    pub fps: u16,

    /// Whether mouse capture is enabled by default.
    pub mouse_enabled: bool,

    /// Ask for confirmation before closing a pane running a foreground process other than an idle shell.
    pub confirm_close_busy_pane: bool,

    /// Color palette / theme compatibility mode.
    pub theme: ThemeMode,

    /// Icon glyph fallback mode.
    pub icons: IconMode,

    /// Explicit shell binary path; if `None`, falls back to `$SHELL`, `/bin/bash`, then `/bin/sh`.
    pub default_shell: Option<String>,

    /// Translate mouse wheel events into `Up`/`Down` arrow keys for alternate-screen apps
    /// that do not enable mouse tracking (e.g. `less`, `man`).
    pub alt_screen_scroll_fallback: bool,

    /// Customizable keyboard shortcuts and optional prefix key.
    pub keybindings: KeybindingsConfig,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            scrollback_lines: DEFAULT_SCROLLBACK_LINES,
            fps: DEFAULT_FPS,
            mouse_enabled: true,
            confirm_close_busy_pane: true,
            theme: ThemeMode::Auto,
            icons: IconMode::Auto,
            default_shell: None,
            alt_screen_scroll_fallback: true,
            keybindings: KeybindingsConfig::default(),
        }
    }
}

impl AppConfig {
    /// Clamps numeric fields to safe bounds, logging a warning if any value was adjusted.
    pub fn sanitized(mut self) -> Self {
        let clamped_scrollback = self
            .scrollback_lines
            .clamp(MIN_SCROLLBACK_LINES, MAX_SCROLLBACK_LINES);
        if clamped_scrollback != self.scrollback_lines {
            tracing::warn!(
                configured = self.scrollback_lines,
                clamped = clamped_scrollback,
                "scrollback_lines out of bounds ({MIN_SCROLLBACK_LINES}..={MAX_SCROLLBACK_LINES}), clamped"
            );
            self.scrollback_lines = clamped_scrollback;
        }

        let clamped_fps = self.fps.clamp(MIN_FPS, MAX_FPS);
        if clamped_fps != self.fps {
            tracing::warn!(
                configured = self.fps,
                clamped = clamped_fps,
                "fps out of bounds ({MIN_FPS}..={MAX_FPS}), clamped"
            );
            self.fps = clamped_fps;
        }

        self
    }

    /// Parses an `AppConfig` from a TOML string and clamps out-of-range values.
    pub fn parse_toml(input: &str) -> Result<Self, ConfigError> {
        let config: Self = toml::from_str(input)?;
        Ok(config.sanitized())
    }

    /// Loads `AppConfig` from a specific path.
    ///
    /// If the file does not exist, returns `Ok(AppConfig::default())` without error.
    pub fn load_from_path(path: &Path) -> Result<Self, ConfigError> {
        match std::fs::read_to_string(path) {
            Ok(contents) => Self::parse_toml(&contents),
            Err(err) if err.kind() == ErrorKind::NotFound => Ok(Self::default()),
            Err(err) => Err(ConfigError::Io(err)),
        }
    }

    /// Loads `AppConfig` from the default user config path (`~/.config/rmux/config.toml`).
    pub fn load() -> Result<Self, ConfigError> {
        Self::load_from_path(&resolve_config_path())
    }

    /// Resolves the shell executable to spawn for new panes.
    ///
    /// Order: `self.default_shell` -> `$SHELL` -> `/bin/bash` (if present) -> `/bin/sh`.
    pub fn resolved_shell(&self) -> String {
        if let Some(shell) = self
            .default_shell
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return shell.to_string();
        }
        if let Ok(shell) = std::env::var("SHELL") {
            let trimmed = shell.trim();
            if !trimmed.is_empty() {
                return trimmed.to_string();
            }
        }
        if Path::new("/bin/bash").exists() {
            "/bin/bash".to_string()
        } else {
            "/bin/sh".to_string()
        }
    }

    /// Returns a commented default `config.toml` template for initialization.
    pub fn default_config_toml() -> &'static str {
        r#"# rmux configuration (~/.config/rmux/config.toml)

# Maximum scrollback lines per pane (allowed range: 500..=50000).
# RAM note: ~15-25 MB per pane when full at 5000 lines x 120 columns.
scrollback_lines = 5000

# Target redraw FPS (allowed range: 10..=60). Lower values save SSH bandwidth.
fps = 30

# Capture mouse events (scroll, click tabs/panes, drag borders) on startup.
mouse_enabled = true

# Prompt before closing a pane running an active foreground process.
confirm_close_busy_pane = true

# Color mode: "auto" | "true_color" | "color256" | "minimal_ascii"
theme = "auto"

# Icon mode: "auto" | "nerd_font" | "unicode" | "ascii"
icons = "auto"

# Optional shell override (defaults to $SHELL, /bin/bash, or /bin/sh).
# default_shell = "/bin/zsh"

# Translate mouse wheel to Up/Down arrows in alt-screen apps without mouse tracking (less, man).
alt_screen_scroll_fallback = true

[keybindings]
# Command Mode prefix key (default: "ctrl+b"). Press twice to send a literal Ctrl+B.
# Comment out `prefix` and switch bindings below to e.g. "alt+v" for direct 1-step shortcuts.
prefix = "ctrl+b"
new_window = "t"
split_vertical = "v"
split_horizontal = "h"
close_pane = "c"
detach = "d"
rename_window = "r"
session_picker = "p"
toggle_mouse = "m"
zoom_pane = "z"
focus_left = "left"
focus_right = "right"
focus_up = "up"
focus_down = "down"
resize_left = "shift+left"
resize_right = "shift+right"
resize_up = "shift+up"
resize_down = "shift+down"
scroll_up = "shift+pageup"
scroll_down = "shift+pagedown"
"#
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn default_config_values_match_spec() {
        let cfg = AppConfig::default();
        assert_eq!(cfg.scrollback_lines, 5_000);
        assert_eq!(cfg.fps, 30);
        assert!(cfg.mouse_enabled);
        assert!(cfg.confirm_close_busy_pane);
        assert_eq!(cfg.theme, ThemeMode::Auto);
        assert_eq!(cfg.icons, IconMode::Auto);
        assert_eq!(cfg.default_shell, None);
        assert!(cfg.alt_screen_scroll_fallback);
        assert_eq!(cfg.keybindings.prefix.as_deref(), Some("ctrl+b"));
        assert_eq!(cfg.keybindings.new_window, "t");
        assert_eq!(cfg.keybindings.split_vertical, "v");
        assert_eq!(cfg.keybindings.split_horizontal, "h");
        assert_eq!(cfg.keybindings.close_pane, "c");
        assert_eq!(cfg.keybindings.detach, "d");
    }

    #[test]
    fn parse_partial_toml_uses_serde_defaults() {
        let input = r#"
            fps = 45
            theme = "color256"
            icons = "ascii"
            mouse_enabled = false
        "#;
        let cfg = AppConfig::parse_toml(input).unwrap();
        assert_eq!(cfg.fps, 45);
        assert_eq!(cfg.theme, ThemeMode::Color256);
        assert_eq!(cfg.icons, IconMode::Ascii);
        assert!(!cfg.mouse_enabled);
        // Unspecified fields retain defaults
        assert_eq!(cfg.scrollback_lines, DEFAULT_SCROLLBACK_LINES);
        assert!(cfg.confirm_close_busy_pane);
        assert!(cfg.alt_screen_scroll_fallback);
        assert_eq!(cfg.keybindings, KeybindingsConfig::default());
    }

    #[test]
    fn out_of_bounds_scrollback_and_fps_are_clamped() {
        let low = AppConfig::parse_toml("scrollback_lines = 10\nfps = 1").unwrap();
        assert_eq!(low.scrollback_lines, MIN_SCROLLBACK_LINES);
        assert_eq!(low.fps, MIN_FPS);

        let high = AppConfig::parse_toml("scrollback_lines = 999999\nfps = 240").unwrap();
        assert_eq!(high.scrollback_lines, MAX_SCROLLBACK_LINES);
        assert_eq!(high.fps, MAX_FPS);
    }

    #[test]
    fn parse_custom_keybindings_with_prefix() {
        let input = r#"
            [keybindings]
            prefix = "ctrl+a"
            split_vertical = "pipe"
            split_horizontal = "s"
            detach = "q"
        "#;
        let cfg = AppConfig::parse_toml(input).unwrap();
        assert_eq!(cfg.keybindings.prefix.as_deref(), Some("ctrl+a"));
        assert_eq!(cfg.keybindings.split_vertical, "pipe");
        assert_eq!(cfg.keybindings.split_horizontal, "s");
        assert_eq!(cfg.keybindings.detach, "q");
        // Unspecified keybindings retain defaults
        assert_eq!(cfg.keybindings.new_window, "t");
        assert_eq!(cfg.keybindings.close_pane, "c");
    }

    #[test]
    fn default_config_template_parses_cleanly() {
        let cfg = AppConfig::parse_toml(AppConfig::default_config_toml()).unwrap();
        assert_eq!(cfg, AppConfig::default());
    }

    #[test]
    fn missing_config_file_falls_back_to_default() {
        let missing = PathBuf::from("/tmp/rmux-nonexistent-config-test-file.toml");
        let cfg = AppConfig::load_from_path(&missing).unwrap();
        assert_eq!(cfg, AppConfig::default());
    }

    #[test]
    fn resolved_shell_uses_explicit_default_shell() {
        let cfg = AppConfig {
            default_shell: Some("/usr/bin/fish".to_string()),
            ..AppConfig::default()
        };
        assert_eq!(cfg.resolved_shell(), "/usr/bin/fish");
    }
}
