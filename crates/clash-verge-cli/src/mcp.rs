use crate::{
    bridge::BridgeClient,
    commands::{self, CommandSpec, GlobalOptions, ParamKind, build_mcp_args},
    mihomo::{self, MihomoAction, MihomoParam},
};
use anyhow::{Context as _, Result, bail};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader, BufWriter};

const PROTOCOL_VERSION: &str = "2024-11-05";

const BRIDGE_TOOLS: &[&str] = &[
    "get_system_info",
    "get_verge_config",
    "patch_verge_config",
    "get_runtime_config",
    "get_runtime_yaml",
    "patch_clash_config",
    "get_clash_info",
    "get_clash_mode",
    "patch_clash_mode",
    "restart_core",
    "change_clash_core",
    "get_profiles",
    "enhance_profiles",
    "import_profile",
    "update_profile",
    "patch_profiles_config",
    "delete_profile",
    "get_proxy_view",
    "switch_proxy_node",
    "set_proxy_chain",
    "get_dns_config_content",
    "save_dns_config",
    "apply_dns_config",
    "validate_dns_config",
    "get_runtime_state",
    "install_service",
    "uninstall_service",
    "repair_service",
    "create_local_backup",
    "list_local_backup",
    "restore_local_backup",
    "get_unlock_items",
    "upgrade_clash_core",
    "is_clash_core_installed",
    "get_sys_proxy",
    "test_delay",
    "get_connectivity_check_status",
    "run_connectivity_check_now",
    "get_connectivity_candidates",
];

const MIHOMO_TOOLS: &[&str] = &[
    "version",
    "configs_get",
    "configs_patch",
    "configs_reload",
    "rules",
    "rule_providers",
    "rule_provider_update",
    "connections",
    "connection_close",
    "connections_close_all",
    "proxies",
    "proxy_select",
    "proxy_delay",
    "proxy_healthcheck",
    "proxy_providers",
    "proxy_provider_update",
    "geoip",
    "geoip_update",
];

pub fn tools_list() -> Vec<Value> {
    let mut tools = Vec::new();
    for name in BRIDGE_TOOLS {
        if let Some(spec) = commands::command_by_name(name) {
            tools.push(bridge_tool(spec));
        }
    }
    for name in MIHOMO_TOOLS {
        if let Ok(action) = mihomo::action_by_name(name) {
            tools.push(mihomo_tool(action));
        }
    }
    tools
}

fn bridge_tool(spec: &CommandSpec) -> Value {
    let mut properties = serde_json::Map::new();
    let mut required = Vec::new();
    for param in spec.params {
        properties.insert(param.name.to_owned(), param_schema(param.kind, param.description));
        if param.required {
            required.push(json!(param.name));
        }
    }
    json!({
        "name": spec.name,
        "description": spec.description,
        "inputSchema": {
            "type": "object",
            "properties": Value::Object(properties),
            "required": required,
        },
    })
}

fn mihomo_tool(action: &MihomoAction) -> Value {
    let mut properties = serde_json::Map::new();
    let mut required = Vec::new();
    for param in action.params {
        properties.insert(param.name.to_owned(), mihomo_param_schema(*param));
        if param.required {
            required.push(json!(param.name));
        }
    }
    json!({
        "name": format!("mihomo_{}", action.name),
        "description": action.description,
        "inputSchema": {
            "type": "object",
            "properties": Value::Object(properties),
            "required": required,
        },
    })
}

fn param_schema(kind: ParamKind, description: &str) -> Value {
    match kind {
        ParamKind::Text => json!({ "type": "string", "description": description }),
        ParamKind::Bool => json!({ "type": "boolean", "description": description }),
        ParamKind::Json => json!({ "description": description }),
        ParamKind::StringList => json!({
            "type": "array",
            "items": { "type": "string" },
            "description": description,
        }),
    }
}

fn mihomo_param_schema(param: MihomoParam) -> Value {
    let mut schema = serde_json::Map::new();
    if !param.json_value {
        schema.insert("type".to_owned(), json!("string"));
    }
    schema.insert("description".to_owned(), json!(param.description));
    Value::Object(schema)
}

pub async fn serve(globals: &GlobalOptions) -> Result<()> {
    let reader = BufReader::new(tokio::io::stdin());
    let mut lines = reader.lines();
    let mut output = BufWriter::new(tokio::io::stdout());

    while let Some(line) = lines.next_line().await.context("failed to read MCP stdin")? {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let response = match serde_json::from_str::<Value>(line) {
            Ok(request) => handle_message(&request, globals).await,
            Err(error) => Some(json!({
                "jsonrpc": "2.0",
                "id": Value::Null,
                "error": { "code": -32700, "message": error.to_string() },
            })),
        };
        if let Some(response) = response {
            let encoded = serde_json::to_string(&response).context("failed to encode MCP response")?;
            output
                .write_all(encoded.as_bytes())
                .await
                .context("failed to write MCP stdout")?;
            output.write_all(b"\n").await.context("failed to write MCP stdout")?;
            output.flush().await.context("failed to flush MCP stdout")?;
        }
    }
    Ok(())
}

async fn handle_message(request: &Value, globals: &GlobalOptions) -> Option<Value> {
    let id = request.get("id").cloned();
    let Some(method) = request.get("method").and_then(Value::as_str) else {
        return id.map(|id| rpc_error(id, -32600, "Invalid Request"));
    };
    let params = request.get("params").cloned().unwrap_or_else(|| json!({}));
    if !params.is_object() {
        return id.map(|id| rpc_error(id, -32602, "Invalid params"));
    }
    let result = match method {
        "initialize" => Ok(initialize_result(&params)),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": tools_list() })),
        "tools/call" => Ok(call_tool(&params, globals).await),
        "notifications/initialized" | "notifications/cancelled" => return None,
        _ => Err((-32601, format!("Method not found: {method}"))),
    };
    let id = id?;
    match result {
        Ok(value) => Some(json!({ "jsonrpc": "2.0", "id": id, "result": value })),
        Err((code, message)) => Some(rpc_error(id, code, &message)),
    }
}

fn initialize_result(params: &Value) -> Value {
    let version = params
        .get("protocolVersion")
        .and_then(Value::as_str)
        .unwrap_or(PROTOCOL_VERSION);
    json!({
        "protocolVersion": version,
        "capabilities": { "tools": { "listChanged": false } },
        "serverInfo": {
            "name": "clash-verge-cli",
            "version": env!("CARGO_PKG_VERSION"),
        },
    })
}

async fn call_tool(params: &Value, globals: &GlobalOptions) -> Value {
    let Some(name) = params.get("name").and_then(Value::as_str) else {
        return tool_error("Missing tool name");
    };
    let arguments = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
    match dispatch_tool(name, &arguments, globals).await {
        Ok(value) => {
            let text = serde_json::to_string_pretty(&value).unwrap_or_else(|_| value.to_string());
            json!({ "content": [{ "type": "text", "text": text }] })
        }
        Err(error) => tool_error(&format!("{error:#}")),
    }
}

fn tool_error(message: &str) -> Value {
    json!({
        "content": [{ "type": "text", "text": message }],
        "isError": true,
    })
}

async fn dispatch_tool(name: &str, arguments: &Value, globals: &GlobalOptions) -> Result<Value> {
    if let Some(spec) = commands::command_by_name(name)
        && BRIDGE_TOOLS.contains(&spec.name)
    {
        let args = build_mcp_args(spec, arguments)?;
        let bridge = BridgeClient::connect(globals.instance_file.as_deref(), globals.timeout_secs)?;
        return bridge.invoke(spec.name, args).await;
    }
    if let Some(action_name) = name.strip_prefix("mihomo_")
        && let Ok(action) = mihomo::action_by_name(action_name)
        && MIHOMO_TOOLS.contains(&action.name)
    {
        let bridge = BridgeClient::connect(globals.instance_file.as_deref(), globals.timeout_secs)?;
        let client = mihomo::MihomoClient::connect(&bridge, globals).await?;
        return mihomo::execute_action(&client, action, arguments).await;
    }
    bail!("unknown tool: {name}")
}

fn rpc_error(id: Value, code: i64, message: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": { "code": code, "message": message },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_catalog_size_and_schema() {
        let tools = tools_list();
        assert!(tools.len() >= 40 && tools.len() <= 60);
        for tool in &tools {
            assert!(tool.get("name").is_some());
            assert!(tool.get("description").is_some());
            assert_eq!(tool["inputSchema"]["type"], "object");
        }
    }

    #[test]
    fn protocol_methods() {
        assert_eq!(initialize_result(&json!({}))["protocolVersion"], PROTOCOL_VERSION);
        let error = rpc_error(json!(1), -32601, "nope");
        assert_eq!(error["error"]["code"], -32601);
    }
}
