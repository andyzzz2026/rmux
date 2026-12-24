# `rmux` User Guide

`rmux` is a lightweight, mouse-friendly terminal multiplexer built in Rust for DevOps and VPS administration over SSH.

## Quick Start

```bash
rmux                    # Create or attach to the default session
rmux -s work            # Create or attach to a named session ("work")
rmux attach work        # Attach to an existing session (fails if missing)
rmux ls                 # List active sessions (never auto-spawns a server)
rmux kill work          # Stop a session and its panes (never auto-spawns)
rmux init-config        # Generate ~/.config/rmux/config.toml
rmux server             # Run the background server daemon manually
```

## Installing on a Linux VPS

Build a single static binary with `musl` (requires `rustup target add x86_64-unknown-linux-musl` and a musl linker):

```bash
./scripts/build-musl.sh                           # x86_64 VPS
./scripts/build-musl.sh aarch64-unknown-linux-musl # ARM64 VPS
```

Then copy the binary to your server:

```bash
scp target/x86_64-unknown-linux-musl/release/rmux user@vps:/usr/local/bin/rmux
```

## Default Shortcuts & Mouse Actions

Press **`Ctrl+B`** once to enter **Sticky Command Mode**. The bottom status bar switches to an inline mnemonic menu and **stays active** so you can move across panes, resize borders, or switch tabs continuously without re-pressing `Ctrl+B`. Press **`Esc`** or **`Enter`** to return to the shell (`D` Detach, `R` Rename, and `P` Session Picker exit automatically; pressing `Ctrl+B` twice sends a literal `Ctrl+B` to the shell):

| Action | Command Mode (`Ctrl+B` then…) | Mouse Action |
| --- | --- | --- |
| Scroll history | `Shift+PgUp` / `Shift+PgDn` or `Alt+PgUp` / `Alt+PgDn` (direct) | Mouse wheel over any pane |
| New window (tab) | `T` | Click `[+]` on tab bar or `[T] + Tab` |
| Split vertical / horizontal | `V` / `H` | Click `[V] Split V` / `[H] Split H` |
| Close pane | `C` (prompts if busy) | Click `[C] Close` |
| Move focus | `Arrows` (`← / → / ↑ / ↓`) | Click inside a pane |
| Resize active border | `Shift+Arrows` (`Shift+← / → / ↑ / ↓`) | Drag border between two panes |
| Switch tab | `1..9` | Click tab title |
| Rename tab | `R` | Double-click tab title |
| Switch session | `P` | Click session badge (`● work`) |
| Toggle mouse capture | `M` | Click `● Mouse: ON/OFF` |
| Zoom / maximize pane | `Z` | — |
| Detach (keep running) | `D` | Click `[D] Detach` |

### Shortcut & Zoom Details

- **Switching tabs (`Ctrl+B`, then `1` … `9`):** Built-in shortcut (not a configurable field in `[keybindings]`) that jumps directly to tab 1–9. If you disable `prefix` to use direct mode, it automatically becomes `Alt+1` … `Alt+9`.
- **Focusing & resizing panes (`← / → / ↑ / ↓` & `Shift+← / → / ↑ / ↓`):**
  - Focus keys map to `focus_left`, `focus_right`, `focus_up`, and `focus_down` in `[keybindings]`.
  - Resize keys map to `resize_left`, `resize_right`, `resize_up`, and `resize_down`.
  - While a pane is zoomed, directional focus does not switch away to hidden panes.
- **Zooming / maximizing a pane (`Ctrl+B`, then `Z`):**
  - Toggles maximize/restore for the active pane (`zoom_pane = "z"` in `[keybindings]`) so it fills the entire workspace and hides split borders.
  - **UI indicators:** When zoomed, the tab bar appends `Z` to the tab label (e.g. `1:bash*Z`) and the pane border title shows `(Zoomed)`.
  - **Auto-unzoom:** Zoom is automatically cleared when you split a pane, close the zoomed pane, close panes until only one remains, or switch focus to another pane.
  - Zoom currently has no mouse action; use `Ctrl+B` then `Z` (or your rebound `zoom_pane` key).

## Customizing `~/.config/rmux/config.toml`

Run `rmux init-config` to generate a commented template.

### Switching to Direct 1-Step `Alt+<key>` Shortcuts

By default, `rmux` uses Command Mode (`prefix = "ctrl+b"`) to avoid conflicts with `bash`/`zsh` readline (`Alt+D`), `fzf` (`Alt+C`), `nano`/`less` (`Alt+V`), terminal menu bars (`Alt+V` / `Alt+H`), macOS `Option` keys, and Web SSH browsers.

If you prefer direct 1-step shortcuts without a prefix, comment out `prefix` and rebind your keys in `[keybindings]`:

```toml
[keybindings]
# prefix = "ctrl+b"
new_window = "alt+t"
split_vertical = "alt+v"
split_horizontal = "alt+h"
close_pane = "alt+c"
detach = "alt+q"
rename_window = "alt+r"
session_picker = "alt+p"
toggle_mouse = "alt+m"
zoom_pane = "alt+z"
focus_left = "alt+left"
focus_right = "alt+right"
focus_up = "alt+up"
focus_down = "alt+down"
resize_left = "alt+shift+left"
resize_right = "alt+shift+right"
resize_up = "alt+shift+up"
resize_down = "alt+shift+down"
```

When `prefix` is enabled, press `Ctrl+B` twice to send a literal `Ctrl+B` to the shell. Some terminals intercept `Shift+PgUp/PgDn`, so `Alt+PgUp/PgDn` always works directly as a scroll alias.

### RAM Budget for `scrollback_lines`

Each terminal cell uses roughly 24–40 bytes, so `scrollback_lines = 5000` at 120 columns uses about **15–25 MB per pane** when full. Lower this value on small VPS instances (512 MB–1 GB RAM).

## Copying Text over SSH

- **Quick terminal copy:** Hold **`Shift` + drag** with the mouse to use your terminal's native selection while mouse capture is enabled.
- **OSC 52 clipboard sync:** When apps inside a pane (such as `vim`) emit `OSC 52` sequences, `rmux` validates and forwards the base64 payload verbatim to your outer terminal.
