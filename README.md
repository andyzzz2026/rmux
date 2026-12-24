# rmux

[![Rust](https://img.shields.io/badge/Rust-2021_Edition-orange?logo=rust&logoColor=white)](https://www.rust-lang.org/)
[![Platform](https://img.shields.io/badge/Platform-Linux-blue?logo=linux&logoColor=white)](https://github.com/andyzzz2026/rmux)
[![License](https://img.shields.io/badge/License-MIT%20OR%20Apache--2.0-green)](#license)
[![Release](https://img.shields.io/badge/Release-v0.1.0-informational)](https://github.com/andyzzz2026/rmux/releases)

A lightweight, mouse-friendly terminal multiplexer written in Rust for DevOps and VPS administration over SSH.

Keep long-running sessions alive across SSH disconnects without memorizing tmux prefix combos — `rmux` gives you 1-step `Alt+<key>` shortcuts, natural mouse wheel scrolling, clickable tabs/buttons, drag-to-resize borders, and a single ~2.1 MB release binary.

## Demo

![rmux TUI demo](assets/demo.png)

## Highlights

- **Sticky Command Mode (`Ctrl+B`):** Press `Ctrl+B` once and the status bar turns into an inline mnemonic menu (`[V]` Split V, `[H]` Split H, `[C]` Close, `[D]` Detach, `[T]` Tab, `[Z]` Zoom, `[1-9]` Tab, `[Esc/Enter]` Exit). Stay in Command Mode to jump across panes or resize continuously — press `Esc` or `Enter` when done. Zero `Alt+<key>` clashes with `bash`, `fzf`, `nano`, `less`, terminal menus, or Web SSH. Still fully configurable via `[keybindings]`, including optional direct `Alt+<key>` bindings.
- **Mouse-first UX:** Scroll history with the mouse wheel on any pane, click tabs and status bar buttons, double-click a tab to rename it, and drag split borders to resize. Compatible with `htop`/`vim` (SGR mouse forwarding) and `less`/`man` (arrow-key fallback).
- **Built for SSH & small VPS instances:** Client–server architecture over Unix domain sockets with 30 FPS dirty-frame throttling, bounded scrollback (default `5000` lines/pane), `Color256` / `MinimalAscii` fallbacks, and `OSC 52` clipboard forwarding.
- **Safe & single binary:** Ships as one self-contained `rmux` binary that handles both the TUI client and the background server daemon (`setsid()` + `Stdio::null()`).

## Architecture

`rmux` separates presentation from PTY execution across a clean client–server boundary over a Unix domain socket (`$XDG_RUNTIME_DIR/rmux/` or `/tmp/rmux-$UID/`):

```mermaid
flowchart LR
    C["rmux Client (ratatui + crossterm)"] <-->|"Unix Socket (u32 + postcard)"| S["rmux Server Daemon"]
    S <-->|"PTY + vt100"| P["Shells / Apps (bash, htop, vim, less)"]
```

### Workspace Crates

| Crate | Role |
| --- | --- |
| `rmux-common` | User configuration (`config.toml`), keybinding schema, runtime/socket path resolution, and file logging |
| `rmux-protocol` | Client–server wire protocol (`ClientMsg` / `ServerMsg`), DTOs, and length-prefixed `u32 + postcard` async codec |
| `rmux-core` | Pure domain logic: sessions, windows, binary split layout tree, geometry, and focus/resize algorithms |
| `rmux-server` | Background daemon managing PTYs (`portable-pty`), `vt100` emulation, smart scrollback, OSC 52 parsing, and multi-client hub |
| `rmux-client` | TUI client (`ratatui` + `crossterm`), configurable keymap, mouse hit-testing/drag, theme/icon fallbacks, and daemon auto-spawn |
| `rmux-cli` | Single `rmux` binary entry point dispatching all CLI subcommands (`attach`, `ls`, `kill`, `server`, `init-config`) |

## Installation

### Requirements

- **Runtime:** Linux (`x86_64` or `aarch64`)
- **Build from source:** Rust toolchain (`edition = "2021"`), `cargo`

### Option 1: Build from Source

```bash
git clone https://github.com/andyzzz2026/rmux.git
cd rmux

cargo build --release -p rmux-cli --bin rmux
sudo install -m 0755 target/release/rmux /usr/local/bin/rmux
```

The release profile enables LTO, `opt-level = "s"`, `codegen-units = 1`, and `strip = true` (~2.1 MB on `x86_64-unknown-linux-gnu`).

### Option 2: Build a Static Binary for Linux Servers (`musl`)

Build a portable, statically linked binary on your workstation and copy it to any Linux VPS with no runtime dependencies:

```bash
git clone https://github.com/andyzzz2026/rmux.git
cd rmux

# x86_64 Linux VPS
./scripts/build-musl.sh

# ARM64 Linux VPS
./scripts/build-musl.sh aarch64-unknown-linux-musl
```

Deploy the binary to your server:

```bash
scp target/x86_64-unknown-linux-musl/release/rmux user@your-server:/tmp/rmux
ssh user@your-server 'sudo install -m 0755 /tmp/rmux /usr/local/bin/rmux && rm /tmp/rmux'
```

Verify the installation:

```bash
rmux --version
```

> **Note:** Cross-compiling with `musl` requires the corresponding Rust target (auto-installed by `scripts/build-musl.sh`) and a `musl` linker toolchain on the build machine.

## Quick Start

```bash
rmux                    # Create or attach to the default session
rmux -s work            # Create or attach to a named session ("work")
rmux attach work        # Attach to an existing session (fails if missing)
rmux ls                 # List active sessions (never auto-spawns a server)
rmux kill work          # Kill a session and its panes (never auto-spawns)
rmux init-config        # Generate ~/.config/rmux/config.toml
rmux server             # Run the background server daemon manually
```

## Default Shortcuts & Mouse Controls

Press **`Ctrl+B`** once to enter **Sticky Command Mode** (the status bar switches to an inline hint menu and stays active so you can navigate, resize, or switch tabs repeatedly without re-pressing `Ctrl+B`). Press **`Esc`** or **`Enter`** to exit (`D` Detach, `R` Rename, and `P` Session Picker exit automatically; pressing `Ctrl+B` twice sends a literal `Ctrl+B` to the shell):

| Action | Command Mode (`Ctrl+B` then…) | Mouse Action |
| --- | --- | --- |
| Scroll history | `Shift+PgUp` / `Shift+PgDn` or `Alt+PgUp` / `Alt+PgDn` (direct) | Mouse wheel over any pane |
| New window (tab) | `T` | Click `[+]` on tab bar or `[T] + Tab` |
| Split vertical / horizontal | `V` / `H` | Click `[V] Split V` / `[H] Split H` |
| Close pane | `C` (prompts if busy) | Click `[C] Close` |
| Focus pane | `Arrows` (`← / → / ↑ / ↓`) | Click inside a pane |
| Resize active border | `Shift+Arrows` (`Shift+← / → / ↑ / ↓`) | Drag border between panes |
| Switch tab | `1..9` | Click tab title |
| Rename tab | `R` | Double-click tab title |
| Switch session | `P` | Click session badge (`● work`) |
| Toggle mouse capture | `M` | Click `● Mouse: ON/OFF` |
| Zoom / maximize pane | `Z` (shows `Z` on tab & `(Zoomed)` on pane) | — |
| Detach (keep running) | `D` | Click `[D] Detach` |

For custom `[keybindings]` (including switching back to direct 1-step `Alt+<key>` shortcuts), SSH copy (`Shift + drag` & `OSC 52`), and `scrollback_lines` RAM tuning, see [USER_GUIDE.md](USER_GUIDE.md).

## Configuration

Generate the default commented config file:

```bash
rmux init-config
```

This creates `~/.config/rmux/config.toml`. You can customize `scrollback_lines` (`500..=50000`), `fps` (`10..=60`), `theme` (`auto`, `true_color`, `color256`, `minimal_ascii`), `icons` (`auto`, `nerd_font`, `unicode`, `ascii`), `default_shell`, and `[keybindings]`.

## Development

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

## License

Dual-licensed under either **MIT** or **Apache-2.0**, at your option.
