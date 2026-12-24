//! Thin development entrypoint for `rmux-client`.

use rmux_client::ClientOptions;
use rmux_common::AppConfig;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let config = AppConfig::load()?;
    rmux_client::run_client(config, ClientOptions::default()).await
}
