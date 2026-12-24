//! Configurable keybinding mapper with optional tmux-style prefix mode.

use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use rmux_common::KeybindingsConfig;
use rmux_protocol::FocusDir;

/// Step size for `Alt+Shift+Arrow` active border resizing.
pub const RESIZE_DELTA_RATIO: f32 = 0.05;

/// Parsed key combination (key code + normalized modifiers).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct KeyCombo {
    pub code: KeyCode,
    pub modifiers: KeyModifiers,
}

impl KeyCombo {
    /// Parses a human-readable keybinding string such as `"alt+shift+left"` or `"ctrl+b"`.
    pub fn parse(spec: &str) -> Option<Self> {
        let trimmed = spec.trim();
        if trimmed.is_empty() {
            return None;
        }

        let mut modifiers = KeyModifiers::NONE;
        let mut key_part: Option<&str> = None;

        for token in trimmed.split('+') {
            let part = token.trim();
            if part.is_empty() {
                continue;
            }
            match part.to_ascii_lowercase().as_str() {
                "alt" | "meta" | "option" => modifiers |= KeyModifiers::ALT,
                "ctrl" | "control" => modifiers |= KeyModifiers::CONTROL,
                "shift" => modifiers |= KeyModifiers::SHIFT,
                "super" => modifiers |= KeyModifiers::SUPER,
                _ => {
                    key_part = Some(part);
                }
            }
        }

        let code = parse_key_code(key_part?)?;
        Some(Self {
            code: normalize_key_code(code),
            modifiers,
        })
    }

    /// Returns `true` if this combo matches `ev` (normalizing ASCII case for char keys).
    pub fn matches(self, ev: KeyEvent) -> bool {
        let code = normalize_key_code(ev.code);
        let mods = normalize_modifiers(ev.modifiers, ev.code);
        let target_mods = normalize_modifiers(self.modifiers, self.code);
        code == self.code && mods == target_mods
    }
}

fn parse_key_code(s: &str) -> Option<KeyCode> {
    let lower = s.to_ascii_lowercase();
    let code = match lower.as_str() {
        "up" => KeyCode::Up,
        "down" => KeyCode::Down,
        "left" => KeyCode::Left,
        "right" => KeyCode::Right,
        "pageup" | "pgup" => KeyCode::PageUp,
        "pagedown" | "pgdn" => KeyCode::PageDown,
        "home" => KeyCode::Home,
        "end" => KeyCode::End,
        "insert" | "ins" => KeyCode::Insert,
        "delete" | "del" => KeyCode::Delete,
        "backspace" | "bs" => KeyCode::Backspace,
        "enter" | "return" => KeyCode::Enter,
        "tab" => KeyCode::Tab,
        "esc" | "escape" => KeyCode::Esc,
        "space" => KeyCode::Char(' '),
        "f1" => KeyCode::F(1),
        "f2" => KeyCode::F(2),
        "f3" => KeyCode::F(3),
        "f4" => KeyCode::F(4),
        "f5" => KeyCode::F(5),
        "f6" => KeyCode::F(6),
        "f7" => KeyCode::F(7),
        "f8" => KeyCode::F(8),
        "f9" => KeyCode::F(9),
        "f10" => KeyCode::F(10),
        "f11" => KeyCode::F(11),
        "f12" => KeyCode::F(12),
        _ => {
            let mut chars = s.chars();
            let ch = chars.next()?;
            if chars.next().is_some() {
                return None;
            }
            KeyCode::Char(ch)
        }
    };
    Some(code)
}

fn normalize_key_code(code: KeyCode) -> KeyCode {
    match code {
        KeyCode::Char(c) if c.is_ascii_alphabetic() => KeyCode::Char(c.to_ascii_lowercase()),
        other => other,
    }
}

fn normalize_modifiers(mods: KeyModifiers, code: KeyCode) -> KeyModifiers {
    let mut out = mods & (KeyModifiers::ALT | KeyModifiers::CONTROL | KeyModifiers::SHIFT);
    // Terminals often report uppercase ASCII chars with SHIFT implied; treat consistently
    // only for alphabetic chars without ALT/CTRL unless SHIFT is explicitly checked.
    if let KeyCode::Char(c) = code {
        if c.is_ascii_uppercase() {
            out |= KeyModifiers::SHIFT;
        }
    }
    out
}

/// High-level multiplexer action triggered by a keybinding.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum KeyAction {
    NewWindow,
    SplitVertical,
    SplitHorizontal,
    ClosePane,
    Detach,
    RenameWindow,
    SessionPicker,
    ToggleMouse,
    ToggleZoom,
    Focus(FocusDir),
    ResizeBorder { dir: FocusDir, delta_ratio: f32 },
    ScrollUp,
    ScrollDown,
    SwitchWindow(usize),
}

/// Result of feeding a [`KeyEvent`] into [`Keymap::match_key`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum KeyMatch {
    /// Matched a multiplexer action; caller should execute it instead of forwarding to PTY.
    Action(KeyAction),
    /// Entered prefix mode and consumed the prefix key event.
    ConsumedPrefix,
    /// User pressed the prefix key twice; forward the literal key to the PTY.
    ForwardLiteral(KeyEvent),
    /// Key was ignored (e.g. key release event) and should not be forwarded.
    Ignored,
    /// Not bound; caller should encode and forward to the focused PTY.
    Unmatched,
}

/// Runtime keybinding table built from [`KeybindingsConfig`].
#[derive(Debug, Clone)]
pub struct Keymap {
    prefix: Option<KeyCombo>,
    prefix_pending: bool,
    bindings: Vec<(KeyCombo, KeyAction)>,
    secondary_scroll_up: KeyCombo,
    secondary_scroll_down: KeyCombo,
}

impl Keymap {
    /// Builds a [`Keymap`] from user configuration.
    pub fn from_config(cfg: &KeybindingsConfig) -> Self {
        let prefix = cfg.prefix.as_deref().and_then(KeyCombo::parse);
        let mut bindings = Vec::with_capacity(20);

        let pairs = [
            (&cfg.new_window, KeyAction::NewWindow),
            (&cfg.split_vertical, KeyAction::SplitVertical),
            (&cfg.split_horizontal, KeyAction::SplitHorizontal),
            (&cfg.close_pane, KeyAction::ClosePane),
            (&cfg.detach, KeyAction::Detach),
            (&cfg.rename_window, KeyAction::RenameWindow),
            (&cfg.session_picker, KeyAction::SessionPicker),
            (&cfg.toggle_mouse, KeyAction::ToggleMouse),
            (&cfg.zoom_pane, KeyAction::ToggleZoom),
            (&cfg.focus_left, KeyAction::Focus(FocusDir::Left)),
            (&cfg.focus_right, KeyAction::Focus(FocusDir::Right)),
            (&cfg.focus_up, KeyAction::Focus(FocusDir::Up)),
            (&cfg.focus_down, KeyAction::Focus(FocusDir::Down)),
            (
                &cfg.resize_left,
                KeyAction::ResizeBorder {
                    dir: FocusDir::Left,
                    delta_ratio: -RESIZE_DELTA_RATIO,
                },
            ),
            (
                &cfg.resize_right,
                KeyAction::ResizeBorder {
                    dir: FocusDir::Right,
                    delta_ratio: RESIZE_DELTA_RATIO,
                },
            ),
            (
                &cfg.resize_up,
                KeyAction::ResizeBorder {
                    dir: FocusDir::Up,
                    delta_ratio: -RESIZE_DELTA_RATIO,
                },
            ),
            (
                &cfg.resize_down,
                KeyAction::ResizeBorder {
                    dir: FocusDir::Down,
                    delta_ratio: RESIZE_DELTA_RATIO,
                },
            ),
            (&cfg.scroll_up, KeyAction::ScrollUp),
            (&cfg.scroll_down, KeyAction::ScrollDown),
        ];

        for (spec, action) in pairs {
            if let Some(combo) = KeyCombo::parse(spec) {
                bindings.push((combo, action));
            } else {
                tracing::warn!(spec = %spec, "ignoring invalid keybinding specification");
            }
        }

        // Secondary scroll aliases (`Alt+PageUp` / `Alt+PageDown`) for terminals that
        // intercept `Shift+PageUp` / `Shift+PageDown` natively.
        let secondary_scroll_up = KeyCombo {
            code: KeyCode::PageUp,
            modifiers: KeyModifiers::ALT,
        };
        let secondary_scroll_down = KeyCombo {
            code: KeyCode::PageDown,
            modifiers: KeyModifiers::ALT,
        };

        Self {
            prefix,
            prefix_pending: false,
            bindings,
            secondary_scroll_up,
            secondary_scroll_down,
        }
    }

    /// Returns `true` if a prefix key is configured and currently armed.
    pub fn is_prefix_pending(&self) -> bool {
        self.prefix_pending
    }

    /// Matches a [`KeyEvent`] against configured bindings and optional prefix state.
    pub fn match_key(&mut self, ev: KeyEvent) -> KeyMatch {
        if ev.kind == KeyEventKind::Release {
            return KeyMatch::Ignored;
        }

        if let Some(prefix) = self.prefix {
            if self.prefix_pending {
                if matches!(ev.code, KeyCode::Esc | KeyCode::Enter) {
                    self.prefix_pending = false;
                    return KeyMatch::Ignored;
                }
                if prefix.matches(ev) {
                    self.prefix_pending = false;
                    return KeyMatch::ForwardLiteral(ev);
                }
                if let Some(action) = self.find_action(ev, true) {
                    // Stay in Sticky Command Mode for navigation, resize, tab switching,
                    // split, zoom, and toggle actions. Only exit automatically for actions
                    // that leave the session or open an interactive modal overlay.
                    if matches!(
                        action,
                        KeyAction::Detach | KeyAction::RenameWindow | KeyAction::SessionPicker
                    ) {
                        self.prefix_pending = false;
                    }
                    return KeyMatch::Action(action);
                }
                // Keep Command Mode active on unmatched keys until Esc/Enter exits it.
                return KeyMatch::Ignored;
            }

            if prefix.matches(ev) {
                self.prefix_pending = true;
                return KeyMatch::ConsumedPrefix;
            }

            // Always allow configured scroll bindings and `Alt+PageUp/PageDown` directly
            // even when Command Mode (prefix) is configured.
            for (combo, action) in &self.bindings {
                if matches!(action, KeyAction::ScrollUp | KeyAction::ScrollDown)
                    && combo.matches(ev)
                {
                    return KeyMatch::Action(*action);
                }
            }
            if self.secondary_scroll_up.matches(ev) {
                return KeyMatch::Action(KeyAction::ScrollUp);
            }
            if self.secondary_scroll_down.matches(ev) {
                return KeyMatch::Action(KeyAction::ScrollDown);
            }

            return KeyMatch::Unmatched;
        }

        if let Some(action) = self.find_action(ev, false) {
            return KeyMatch::Action(action);
        }

        if self.secondary_scroll_up.matches(ev) {
            return KeyMatch::Action(KeyAction::ScrollUp);
        }
        if self.secondary_scroll_down.matches(ev) {
            return KeyMatch::Action(KeyAction::ScrollDown);
        }

        KeyMatch::Unmatched
    }

    fn find_action(&self, ev: KeyEvent, in_prefix_mode: bool) -> Option<KeyAction> {
        for (combo, action) in &self.bindings {
            if combo.matches(ev) {
                return Some(*action);
            }
        }

        // Window switch shortcuts: `Alt+1..9` directly, or `1..9` after prefix.
        if let KeyCode::Char(c @ '1'..='9') = ev.code {
            let mods = ev.modifiers & (KeyModifiers::ALT | KeyModifiers::CONTROL);
            if (in_prefix_mode && mods == KeyModifiers::NONE)
                || (!in_prefix_mode && mods == KeyModifiers::ALT)
            {
                let idx = (c as u8 - b'1') as usize;
                return Some(KeyAction::SwitchWindow(idx));
            }
        }

        None
    }
}
