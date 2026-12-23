pub mod bridge;
pub mod commands;
pub mod mcp;
pub mod mihomo;

use anyhow::Result;
use bridge::BridgeClient;
use commands::{Execution, GlobalOptions};
use serde_json::Value;

pub async fn execute(globals: &GlobalOptions, execution: &Execution) -> Result<Value> {
    match execution {
        Execution::Bridge { command, args } => {
            let bridge = BridgeClient::connect(globals.instance_file.as_deref(), globals.timeout_secs)?;
            bridge.invoke(command, args.clone()).await
        }
        Execution::Mihomo { action, args } => {
            let bridge = BridgeClient::connect(globals.instance_file.as_deref(), globals.timeout_secs)?;
            let client = mihomo::MihomoClient::connect(&bridge, globals).await?;
            mihomo::execute_action(&client, action, args).await
        }
        Execution::RawMihomo { method, path, body } => {
            let bridge = BridgeClient::connect(globals.instance_file.as_deref(), globals.timeout_secs)?;
            let client = mihomo::MihomoClient::connect(&bridge, globals).await?;
            client.request(method, path, body.clone()).await
        }
    }
}
