//! Theme palette, color fallback, and icon fallback for `rmux-client`.

use ratatui::style::Color;
use rmux_common::{IconMode, ThemeMode};
use rmux_protocol::CellColor;

/// Concrete color capability selected for the current terminal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResolvedThemeMode {
    TrueColor,
    Color256,
    MinimalAscii,
}

/// Concrete icon glyph mode selected for the current terminal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResolvedIconMode {
    NerdFont,
    Unicode,
    Ascii,
}

/// Resolves the effective color mode from user config and environment variables.
pub fn resolve_theme_mode(configured: ThemeMode) -> ResolvedThemeMode {
    let colorterm = std::env::var("COLORTERM").ok();
    let term = std::env::var("TERM").ok();
    resolve_theme_mode_from(configured, colorterm.as_deref(), term.as_deref())
}

/// Pure helper for resolving color mode from explicit environment values.
pub fn resolve_theme_mode_from(
    configured: ThemeMode,
    colorterm: Option<&str>,
    term: Option<&str>,
) -> ResolvedThemeMode {
    match configured {
        ThemeMode::TrueColor => ResolvedThemeMode::TrueColor,
        ThemeMode::Color256 => ResolvedThemeMode::Color256,
        ThemeMode::MinimalAscii => ResolvedThemeMode::MinimalAscii,
        ThemeMode::Auto => {
            if let Some(ct) = colorterm {
                let lower = ct.to_ascii_lowercase();
                if lower.contains("truecolor") || lower.contains("24bit") {
                    return ResolvedThemeMode::TrueColor;
                }
            }
            if let Some(t) = term {
                let lower = t.to_ascii_lowercase();
                if lower.contains("256color") {
                    return ResolvedThemeMode::Color256;
                }
                if lower == "dumb" || lower == "vt100" || lower == "linux" {
                    return ResolvedThemeMode::MinimalAscii;
                }
            }
            ResolvedThemeMode::Color256
        }
    }
}

/// Resolves the effective icon mode from user config and environment variables.
pub fn resolve_icon_mode(configured: IconMode) -> ResolvedIconMode {
    let lang = std::env::var("LANG").ok();
    let lc_all = std::env::var("LC_ALL").ok();
    let term = std::env::var("TERM").ok();
    resolve_icon_mode_from(
        configured,
        lang.as_deref(),
        lc_all.as_deref(),
        term.as_deref(),
    )
}

/// Pure helper for resolving icon mode from explicit environment values.
pub fn resolve_icon_mode_from(
    configured: IconMode,
    lang: Option<&str>,
    lc_all: Option<&str>,
    term: Option<&str>,
) -> ResolvedIconMode {
    match configured {
        IconMode::NerdFont => ResolvedIconMode::NerdFont,
        IconMode::Unicode => ResolvedIconMode::Unicode,
        IconMode::Ascii => ResolvedIconMode::Ascii,
        IconMode::Auto => {
            if let Some(t) = term {
                let lower = t.to_ascii_lowercase();
                if lower == "dumb" || lower == "vt100" || lower == "linux" {
                    return ResolvedIconMode::Ascii;
                }
            }
            let utf8 = lc_all
                .or(lang)
                .map(|v| {
                    let lower = v.to_ascii_lowercase();
                    lower.contains("utf-8") || lower.contains("utf8")
                })
                .unwrap_or(false);
            if utf8 {
                ResolvedIconMode::Unicode
            } else {
                ResolvedIconMode::Ascii
            }
        }
    }
}

/// Color palette for the `rmux` TUI chrome.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ThemePalette {
    pub bg: Color,
    pub bar_bg: Color,
    pub fg: Color,
    pub fg_muted: Color,
    pub session_badge_bg: Color,
    pub session_badge_fg: Color,
    pub tab_active_bg: Color,
    pub tab_active_fg: Color,
    pub tab_inactive_fg: Color,
    pub new_tab_bg: Color,
    pub new_tab_fg: Color,
    pub pane_border_focused: Color,
    pub pane_border_inactive: Color,
    pub pane_title_focused_bg: Color,
    pub pane_title_focused_fg: Color,
    pub pane_title_inactive_fg: Color,
    pub scroll_indicator_fg: Color,
    pub scrollbar_track_fg: Color,
    pub scrollbar_thumb_fg: Color,
    pub btn_tab_bg: Color,
    pub btn_split_v_bg: Color,
    pub btn_split_h_bg: Color,
    pub btn_close_bg: Color,
    pub btn_detach_bg: Color,
    pub btn_fg: Color,
    pub mouse_on_bg: Color,
    pub mouse_off_bg: Color,
    pub toast_info_bg: Color,
    pub toast_warn_bg: Color,
    pub toast_error_bg: Color,
    pub toast_fg: Color,
    pub overlay_bg: Color,
    pub overlay_border: Color,
}

impl ThemePalette {
    /// Tokyo Night inspired palette matching `assets/ui_mockup.png`.
    pub fn tokyo_night_truecolor() -> Self {
        Self {
            bg: Color::Rgb(0x1a, 0x1b, 0x26),
            bar_bg: Color::Rgb(0x24, 0x28, 0x3b),
            fg: Color::Rgb(0xc0, 0xca, 0xf5),
            fg_muted: Color::Rgb(0x78, 0x7c, 0x99),
            session_badge_bg: Color::Rgb(0x4f, 0xd6, 0xbe),
            session_badge_fg: Color::Rgb(0x1a, 0x1b, 0x26),
            tab_active_bg: Color::Rgb(0x7a, 0xa2, 0xf7),
            tab_active_fg: Color::Rgb(0x1a, 0x1b, 0x26),
            tab_inactive_fg: Color::Rgb(0xa9, 0xb1, 0xd6),
            new_tab_bg: Color::Rgb(0x2d, 0x3f, 0x3a),
            new_tab_fg: Color::Rgb(0x9e, 0xce, 0x6a),
            pane_border_focused: Color::Rgb(0x7d, 0xcf, 0xff),
            pane_border_inactive: Color::Rgb(0x41, 0x48, 0x68),
            pane_title_focused_bg: Color::Rgb(0x7a, 0xa2, 0xf7),
            pane_title_focused_fg: Color::Rgb(0x1a, 0x1b, 0x26),
            pane_title_inactive_fg: Color::Rgb(0xa9, 0xb1, 0xd6),
            scroll_indicator_fg: Color::Rgb(0xc0, 0xca, 0xf5),
            scrollbar_track_fg: Color::Rgb(0x3b, 0x42, 0x61),
            scrollbar_thumb_fg: Color::Rgb(0x78, 0x7c, 0x99),
            btn_tab_bg: Color::Rgb(0x7a, 0xa2, 0xf7),
            btn_split_v_bg: Color::Rgb(0xbb, 0x9a, 0xf7),
            btn_split_h_bg: Color::Rgb(0xe0, 0xaf, 0x68),
            btn_close_bg: Color::Rgb(0xf7, 0x76, 0x8e),
            btn_detach_bg: Color::Rgb(0x9d, 0x7c, 0xd8),
            btn_fg: Color::Rgb(0x1a, 0x1b, 0x26),
            mouse_on_bg: Color::Rgb(0x9e, 0xce, 0x6a),
            mouse_off_bg: Color::Rgb(0x56, 0x5f, 0x89),
            toast_info_bg: Color::Rgb(0x3d, 0x59, 0xa1),
            toast_warn_bg: Color::Rgb(0xe0, 0xaf, 0x68),
            toast_error_bg: Color::Rgb(0xf7, 0x76, 0x8e),
            toast_fg: Color::Rgb(0x1a, 0x1b, 0x26),
            overlay_bg: Color::Rgb(0x1f, 0x23, 0x35),
            overlay_border: Color::Rgb(0x7d, 0xcf, 0xff),
        }
    }

    /// 256-color approximation of Tokyo Night.
    pub fn color256() -> Self {
        Self {
            bg: Color::Indexed(234),
            bar_bg: Color::Indexed(236),
            fg: Color::Indexed(189),
            fg_muted: Color::Indexed(103),
            session_badge_bg: Color::Indexed(80),
            session_badge_fg: Color::Indexed(234),
            tab_active_bg: Color::Indexed(111),
            tab_active_fg: Color::Indexed(234),
            tab_inactive_fg: Color::Indexed(146),
            new_tab_bg: Color::Indexed(237),
            new_tab_fg: Color::Indexed(149),
            pane_border_focused: Color::Indexed(117),
            pane_border_inactive: Color::Indexed(239),
            pane_title_focused_bg: Color::Indexed(111),
            pane_title_focused_fg: Color::Indexed(234),
            pane_title_inactive_fg: Color::Indexed(146),
            scroll_indicator_fg: Color::Indexed(189),
            scrollbar_track_fg: Color::Indexed(238),
            scrollbar_thumb_fg: Color::Indexed(103),
            btn_tab_bg: Color::Indexed(111),
            btn_split_v_bg: Color::Indexed(141),
            btn_split_h_bg: Color::Indexed(215),
            btn_close_bg: Color::Indexed(210),
            btn_detach_bg: Color::Indexed(140),
            btn_fg: Color::Indexed(234),
            mouse_on_bg: Color::Indexed(149),
            mouse_off_bg: Color::Indexed(60),
            toast_info_bg: Color::Indexed(61),
            toast_warn_bg: Color::Indexed(215),
            toast_error_bg: Color::Indexed(210),
            toast_fg: Color::Indexed(234),
            overlay_bg: Color::Indexed(235),
            overlay_border: Color::Indexed(117),
        }
    }

    /// Basic 16-color/ANSI palette for serial consoles and `TERM=dumb`/`linux`.
    pub fn minimal_ascii() -> Self {
        Self {
            bg: Color::Reset,
            bar_bg: Color::Black,
            fg: Color::Reset,
            fg_muted: Color::DarkGray,
            session_badge_bg: Color::Cyan,
            session_badge_fg: Color::Black,
            tab_active_bg: Color::Blue,
            tab_active_fg: Color::White,
            tab_inactive_fg: Color::Gray,
            new_tab_bg: Color::Black,
            new_tab_fg: Color::Green,
            pane_border_focused: Color::Cyan,
            pane_border_inactive: Color::DarkGray,
            pane_title_focused_bg: Color::Cyan,
            pane_title_focused_fg: Color::Black,
            pane_title_inactive_fg: Color::Gray,
            scroll_indicator_fg: Color::Yellow,
            scrollbar_track_fg: Color::DarkGray,
            scrollbar_thumb_fg: Color::White,
            btn_tab_bg: Color::Blue,
            btn_split_v_bg: Color::Magenta,
            btn_split_h_bg: Color::Yellow,
            btn_close_bg: Color::Red,
            btn_detach_bg: Color::Cyan,
            btn_fg: Color::Black,
            mouse_on_bg: Color::Green,
            mouse_off_bg: Color::DarkGray,
            toast_info_bg: Color::Blue,
            toast_warn_bg: Color::Yellow,
            toast_error_bg: Color::Red,
            toast_fg: Color::Black,
            overlay_bg: Color::Black,
            overlay_border: Color::Cyan,
        }
    }
}

/// Glyph set for UI icons across Nerd Font, Unicode, and plain ASCII modes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ThemeIcons {
    pub session_dot: &'static str,
    pub clock: &'static str,
    pub scroll_up: &'static str,
    pub pane_prefix: &'static str,
    pub tab_overflow_left: &'static str,
    pub tab_overflow_right: &'static str,
    pub scrollbar_track: &'static str,
    pub scrollbar_thumb: &'static str,
    pub border_h: char,
    pub border_v: char,
    pub border_tl: char,
    pub border_tr: char,
    pub border_bl: char,
    pub border_br: char,
}

impl ThemeIcons {
    pub fn nerd_font() -> Self {
        Self {
            session_dot: "●",
            clock: "\u{f017}",
            scroll_up: "▲",
            pane_prefix: "\u{f120}",
            tab_overflow_left: "‹",
            tab_overflow_right: "›",
            scrollbar_track: "│",
            scrollbar_thumb: "┃",
            border_h: '─',
            border_v: '│',
            border_tl: '╭',
            border_tr: '╮',
            border_bl: '╰',
            border_br: '╯',
        }
    }

    pub fn unicode() -> Self {
        Self {
            session_dot: "●",
            clock: "◷",
            scroll_up: "▲",
            pane_prefix: "□",
            tab_overflow_left: "‹",
            tab_overflow_right: "›",
            scrollbar_track: "│",
            scrollbar_thumb: "█",
            border_h: '─',
            border_v: '│',
            border_tl: '╭',
            border_tr: '╮',
            border_bl: '╰',
            border_br: '╯',
        }
    }

    pub fn ascii() -> Self {
        Self {
            session_dot: "*",
            clock: "",
            scroll_up: "",
            pane_prefix: "",
            tab_overflow_left: "<",
            tab_overflow_right: ">",
            scrollbar_track: "|",
            scrollbar_thumb: "#",
            border_h: '-',
            border_v: '|',
            border_tl: '+',
            border_tr: '+',
            border_bl: '+',
            border_br: '+',
        }
    }
}

/// Complete resolved theme used during rendering.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Theme {
    pub mode: ResolvedThemeMode,
    pub icon_mode: ResolvedIconMode,
    pub palette: ThemePalette,
    pub icons: ThemeIcons,
}

impl Theme {
    /// Builds a [`Theme`] from explicit resolved modes.
    pub fn from_resolved(mode: ResolvedThemeMode, icon_mode: ResolvedIconMode) -> Self {
        let palette = match mode {
            ResolvedThemeMode::TrueColor => ThemePalette::tokyo_night_truecolor(),
            ResolvedThemeMode::Color256 => ThemePalette::color256(),
            ResolvedThemeMode::MinimalAscii => ThemePalette::minimal_ascii(),
        };
        let icons = match icon_mode {
            ResolvedIconMode::NerdFont => ThemeIcons::nerd_font(),
            ResolvedIconMode::Unicode => ThemeIcons::unicode(),
            ResolvedIconMode::Ascii => ThemeIcons::ascii(),
        };
        Self {
            mode,
            icon_mode,
            palette,
            icons,
        }
    }

    /// Resolves a [`Theme`] from user configuration and the current environment.
    pub fn resolve(theme_mode: ThemeMode, icon_mode: IconMode) -> Self {
        Self::from_resolved(resolve_theme_mode(theme_mode), resolve_icon_mode(icon_mode))
    }

    /// Converts a protocol [`CellColor`] into a `ratatui` color respecting the active mode.
    pub fn map_cell_color(&self, color: CellColor) -> Color {
        match (self.mode, color) {
            (_, CellColor::Default) => Color::Reset,
            (ResolvedThemeMode::TrueColor, CellColor::Rgb(r, g, b)) => Color::Rgb(r, g, b),
            (ResolvedThemeMode::TrueColor, CellColor::Indexed(i)) => Color::Indexed(i),
            (ResolvedThemeMode::Color256, CellColor::Indexed(i)) => Color::Indexed(i),
            (ResolvedThemeMode::Color256, CellColor::Rgb(r, g, b)) => {
                Color::Indexed(rgb_to_xterm256(r, g, b))
            }
            (ResolvedThemeMode::MinimalAscii, CellColor::Indexed(i)) => indexed_to_basic16(i),
            (ResolvedThemeMode::MinimalAscii, CellColor::Rgb(r, g, b)) => {
                indexed_to_basic16(rgb_to_xterm256(r, g, b))
            }
        }
    }
}

/// Converts an RGB triple to the nearest xterm-256 palette index (6x6x6 color cube).
fn rgb_to_xterm256(r: u8, g: u8, b: u8) -> u8 {
    let r6 = (u16::from(r) * 5 + 127) / 255;
    let g6 = (u16::from(g) * 5 + 127) / 255;
    let b6 = (u16::from(b) * 5 + 127) / 255;
    16 + (36 * r6 + 6 * g6 + b6) as u8
}

/// Collapses an xterm-256 index down to a basic 16-color ANSI color.
fn indexed_to_basic16(idx: u8) -> Color {
    match idx {
        0 => Color::Black,
        1 => Color::Red,
        2 => Color::Green,
        3 => Color::Yellow,
        4 => Color::Blue,
        5 => Color::Magenta,
        6 => Color::Cyan,
        7 => Color::Gray,
        8 => Color::DarkGray,
        9 => Color::LightRed,
        10 => Color::LightGreen,
        11 => Color::LightYellow,
        12 => Color::LightBlue,
        13 => Color::LightMagenta,
        14 => Color::LightCyan,
        15 => Color::White,
        _ => Color::Reset,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_theme_mode_detects_truecolor_256_and_minimal() {
        assert_eq!(
            resolve_theme_mode_from(ThemeMode::Auto, Some("truecolor"), Some("xterm-256color")),
            ResolvedThemeMode::TrueColor
        );
        assert_eq!(
            resolve_theme_mode_from(ThemeMode::Auto, None, Some("xterm-256color")),
            ResolvedThemeMode::Color256
        );
        assert_eq!(
            resolve_theme_mode_from(ThemeMode::Auto, None, Some("dumb")),
            ResolvedThemeMode::MinimalAscii
        );
        assert_eq!(
            resolve_theme_mode_from(
                ThemeMode::MinimalAscii,
                Some("truecolor"),
                Some("xterm-256color")
            ),
            ResolvedThemeMode::MinimalAscii
        );
    }

    #[test]
    fn resolve_icon_mode_falls_back_to_ascii_without_utf8() {
        assert_eq!(
            resolve_icon_mode_from(IconMode::Auto, Some("en_US.UTF-8"), None, Some("xterm")),
            ResolvedIconMode::Unicode
        );
        assert_eq!(
            resolve_icon_mode_from(IconMode::Auto, Some("C"), None, Some("xterm")),
            ResolvedIconMode::Ascii
        );
        assert_eq!(
            resolve_icon_mode_from(IconMode::Auto, Some("en_US.UTF-8"), None, Some("linux")),
            ResolvedIconMode::Ascii
        );
    }

    #[test]
    fn minimal_ascii_never_emits_rgb_colors() {
        let theme = Theme::from_resolved(ResolvedThemeMode::MinimalAscii, ResolvedIconMode::Ascii);
        assert!(!matches!(
            theme.map_cell_color(CellColor::Rgb(12, 34, 56)),
            Color::Rgb(_, _, _)
        ));
        assert!(!matches!(
            theme.map_cell_color(CellColor::Indexed(196)),
            Color::Rgb(_, _, _)
        ));
    }
}
