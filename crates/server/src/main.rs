//! Thin development entrypoint for `rmux-server`.

use rmux_common::AppConfig;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let config = AppConfig::load()?;
    rmux_server::run_server(config, None).await
}
