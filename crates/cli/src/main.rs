//! Single-binary CLI entry point for `rmux`.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand};
use rmux_client::{kill_session, list_sessions, run_client, ClientOptions};
use rmux_common::{resolve_config_path, AppConfig};
use rmux_server::run_server;

#[derive(Debug, Parser)]
#[command(
    name = "rmux",
    version,
    about = "Friendly terminal multiplexer for SSH and VPS administration"
)]
struct Cli {
    /// Session name to create or attach to when running without a subcommand.
    #[arg(short = 's', long = "session", value_name = "NAME")]
    session: Option<String>,

    /// Explicit Unix domain socket path (also configurable via RMUX_SOCKET_PATH).
    #[arg(long = "socket", value_name = "PATH", global = true)]
    socket: Option<PathBuf>,

    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// Attach to an existing session without creating a new one.
    Attach {
        /// Name of the existing session.
        name: String,
    },
    /// List running sessions (never auto-spawns the server).
    Ls,
    /// Terminate a named session (never auto-spawns the server).
    Kill {
        /// Name of the session to kill.
        name: String,
    },
    /// Run the background server daemon directly.
    Server,
    /// Write a commented default configuration file (~/.config/rmux/config.toml).
    InitConfig {
        /// Overwrite the config file if it already exists.
        #[arg(short, long)]
        force: bool,
        /// Optional output path (defaults to ~/.config/rmux/config.toml).
        #[arg(short, long, value_name = "PATH")]
        path: Option<PathBuf>,
    },
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let socket_path = cli
        .socket
        .or_else(|| std::env::var_os("RMUX_SOCKET_PATH").map(PathBuf::from));

    match cli.command {
        None => {
            let config = AppConfig::load().context("failed to load rmux config")?;
            let options = ClientOptions {
                session_name: cli.session,
                socket_path,
                create_if_missing: true,
            };
            run_client(config, options).await
        }
        Some(Commands::Attach { name }) => {
            let config = AppConfig::load().context("failed to load rmux config")?;
            let options = ClientOptions {
                session_name: Some(name),
                socket_path,
                create_if_missing: false,
            };
            run_client(config, options).await
        }
        Some(Commands::Ls) => handle_ls(socket_path.as_deref()).await,
        Some(Commands::Kill { name }) => handle_kill(socket_path.as_deref(), &name).await,
        Some(Commands::Server) => {
            let config = AppConfig::load().context("failed to load rmux config")?;
            run_server(config, socket_path).await
        }
        Some(Commands::InitConfig { force, path }) => handle_init_config(path.as_deref(), force),
    }
}

async fn handle_ls(socket_path: Option<&Path>) -> Result<()> {
    if let Some(path) = socket_path {
        if !path.exists() {
            println!("No active sessions.");
            return Ok(());
        }
    } else if !rmux_common::resolve_socket_path(None).exists() {
        println!("No active sessions.");
        return Ok(());
    }

    match list_sessions(socket_path).await {
        Ok(sessions) if sessions.is_empty() => {
            println!("No active sessions.");
            Ok(())
        }
        Ok(sessions) => {
            for s in sessions {
                println!(
                    "{}: {} window(s), {} pane(s), {} attached",
                    s.name, s.window_count, s.pane_count, s.attached_clients
                );
            }
            Ok(())
        }
        Err(err) => {
            // If socket file is stale / server is unreachable, report no sessions cleanly.
            let msg = format!("{err:#}");
            if msg.contains("no rmux server running") {
                println!("No active sessions.");
                Ok(())
            } else {
                Err(err)
            }
        }
    }
}

async fn handle_kill(socket_path: Option<&Path>, name: &str) -> Result<()> {
    let existed = kill_session(socket_path, name)
        .await
        .with_context(|| format!("failed to kill session '{name}'"))?;
    if !existed {
        bail!("session '{name}' does not exist");
    }
    println!("Killed session '{name}'.");
    Ok(())
}

fn handle_init_config(path_override: Option<&Path>, force: bool) -> Result<()> {
    let target = path_override
        .map(Path::to_path_buf)
        .unwrap_or_else(resolve_config_path);

    if target.exists() && !force {
        bail!(
            "config file already exists at {} (use --force to overwrite)",
            target.display()
        );
    }

    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("failed to create directory {}", parent.display()))?;
    }

    fs::write(&target, AppConfig::default_config_toml())
        .with_context(|| format!("failed to write config file {}", target.display()))?;
    println!("Wrote default config to {}", target.display());
    Ok(())
}
