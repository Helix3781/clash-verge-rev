use crate::commands;
use anyhow::{Context as _, Result, bail};
use reqwest::{Client, StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{fs, path::PathBuf, time::Duration};

const APP_ID_RELEASE: &str = "io.github.clash-verge-rev.clash-verge-rev";
const APP_ID_DEV: &str = "io.github.clash-verge-rev.clash-verge-rev.dev";
const INSTANCE_RECORD_FILE: &str = "singleton-instance.json";
const INSTANCE_TOKEN_HEADER: &str = "x-instance-token";
const CHANNEL_SENTINEL: &str = "__CHANNEL__:4294967295";
const DEFAULT_TIMEOUT_SECS: u64 = 120;

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct InstanceRecord {
    pub port: u16,
    pub token: String,
}

#[derive(Debug, Clone)]
pub struct BridgeClient {
    record: InstanceRecord,
    http: Client,
    base_url: String,
}

#[derive(Debug, Deserialize)]
struct InvokeResponse {
    ok: bool,
    data: Option<Value>,
    error: Option<Value>,
}

impl BridgeClient {
    pub fn connect(instance_file: Option<&str>, timeout_secs: Option<u64>) -> Result<Self> {
        let record = load_instance_record(instance_file)?;
        let timeout = Duration::from_secs(timeout_secs.unwrap_or(DEFAULT_TIMEOUT_SECS));
        let http = Client::builder()
            .no_proxy()
            .timeout(timeout)
            .build()
            .context("failed to build http client")?;
        let base_url = format!("http://127.0.0.1:{}", record.port);
        Ok(Self { record, http, base_url })
    }

    pub const fn record(&self) -> &InstanceRecord {
        &self.record
    }

    pub async fn invoke(&self, command: &str, args: Value) -> Result<Value> {
        let url = format!("{}/commands/invoke", self.base_url);
        let body = json!({ "cmd": command, "args": normalize_args(command, args) });
        let response = match self
            .http
            .post(url)
            .header(INSTANCE_TOKEN_HEADER, &self.record.token)
            .json(&body)
            .send()
            .await
        {
            Ok(response) => response,
            Err(error) if matches!(command, "exit_app" | "restart_app") => {
                let _ = error;
                return Ok(Value::Null);
            }
            Err(error) => {
                return Err(error).with_context(|| format!("failed to reach app command bridge for `{command}`"));
            }
        };

        if response.status() == StatusCode::SERVICE_UNAVAILABLE {
            bail!("Clash Verge is still starting; please retry in a moment");
        }
        if !response.status().is_success() {
            let status = response.status();
            let text = response.text().await.unwrap_or_default();
            bail!("bridge returned HTTP {status}: {text}");
        }

        let raw: Value = response.json().await.context("invalid bridge response json")?;
        let Some(object) = raw.as_object() else {
            return Ok(raw);
        };
        if !object.contains_key("ok") {
            return Ok(raw);
        }
        let envelope: InvokeResponse = serde_json::from_value(raw).context("invalid bridge response envelope")?;
        if envelope.ok {
            Ok(envelope.data.unwrap_or(Value::Null))
        } else {
            bail!("{}", format_error(&envelope.error))
        }
    }

    pub async fn clash_info(&self) -> Result<ClashInfo> {
        let value = self.invoke("get_clash_info", json!({})).await?;
        serde_json::from_value(value).context("invalid get_clash_info response")
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct ClashInfo {
    pub server: String,
    #[serde(default)]
    pub secret: Option<String>,
}

pub fn app_home_dirs() -> Vec<PathBuf> {
    let Some(root) = dirs::data_dir() else {
        return Vec::new();
    };
    vec![root.join(APP_ID_RELEASE), root.join(APP_ID_DEV)]
}

fn load_instance_record(instance_file: Option<&str>) -> Result<InstanceRecord> {
    if let Some(path) = instance_file {
        return read_record(PathBuf::from(path));
    }
    let mut last_error = None;
    for dir in app_home_dirs() {
        let path = dir.join(INSTANCE_RECORD_FILE);
        match read_record(path) {
            Ok(record) => return Ok(record),
            Err(error) => last_error = Some(error),
        }
    }
    Err(last_error.unwrap_or_else(|| anyhow::anyhow!("failed to resolve app data directory")))
        .context("singleton-instance.json not found; is Clash Verge running?")
}

fn read_record(path: PathBuf) -> Result<InstanceRecord> {
    let content = fs::read_to_string(&path).with_context(|| format!("failed to read {}", path.display()))?;
    let record: InstanceRecord =
        serde_json::from_str(&content).with_context(|| format!("failed to parse {}", path.display()))?;
    anyhow::ensure!(
        record.port != 0 && !record.token.is_empty(),
        "invalid singleton instance record in {}",
        path.display()
    );
    Ok(record)
}

fn normalize_args(command: &str, args: Value) -> Value {
    let Some(object) = args.as_object() else {
        return args;
    };
    let mut normalized = serde_json::Map::new();
    for (key, value) in object {
        normalized.insert(commands::to_snake_case(key), value.clone());
    }
    let channel_param = match command {
        "install_update" | "download_clash_core" => Some("on_event"),
        "check_media_unlock" => Some("on_complete"),
        _ => None,
    };
    if let Some(param) = channel_param
        && !normalized.contains_key(param)
    {
        normalized.insert(param.to_owned(), json!(CHANNEL_SENTINEL));
    }
    Value::Object(normalized)
}

fn format_error(error: &Option<Value>) -> String {
    match error {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Object(object)) => object
            .get("detail")
            .and_then(Value::as_str)
            .map_or_else(|| Value::Object(object.clone()).to_string(), str::to_owned),
        Some(other) => other.to_string(),
        None => "bridge command failed".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_top_level_keys_and_injects_channel() {
        let args = normalize_args("install_update", json!({ "version": "1.0.0" }));
        assert_eq!(args["version"], "1.0.0");
        assert_eq!(args["on_event"], CHANNEL_SENTINEL);

        let args = normalize_args(
            "switch_proxy_node",
            json!({ "groupName": "Proxy", "proxyName": "A", "unfix": false }),
        );
        assert_eq!(args["group_name"], "Proxy");
        assert_eq!(args["proxy_name"], "A");
        assert!(args.get("groupName").is_none());
    }

    #[test]
    fn formats_object_errors() {
        let error = Some(json!({ "detail": "core failed", "code": "core_error" }));
        assert_eq!(format_error(&error), "core failed");
    }
}
