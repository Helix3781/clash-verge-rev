use crate::{
    bridge::{BridgeClient, ClashInfo},
    commands::{Execution, GlobalOptions, kebab_case, merge_overrides},
};
use anyhow::{Context as _, Result, bail};
use clap::{Arg, ArgMatches, Command, value_parser};
use reqwest::{Client, Method, StatusCode};
use serde_json::{Value, json};
#[cfg(unix)]
use std::path::PathBuf;
use std::{collections::BTreeMap, time::Duration};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParamLocation {
    Path,
    Query,
    Body,
}

#[derive(Debug, Clone, Copy)]
pub struct MihomoParam {
    pub name: &'static str,
    pub required: bool,
    pub location: ParamLocation,
    pub description: &'static str,
    pub json_value: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct MihomoAction {
    pub name: &'static str,
    pub description: &'static str,
    pub method: &'static str,
    pub path: &'static str,
    pub params: &'static [MihomoParam],
}

const P_PROXY_NAME: &[MihomoParam] = &[MihomoParam {
    name: "name",
    required: true,
    location: ParamLocation::Path,
    description: "Proxy name",
    json_value: false,
}];
const P_RULE_NAME: &[MihomoParam] = &[MihomoParam {
    name: "name",
    required: true,
    location: ParamLocation::Path,
    description: "Rule provider name",
    json_value: false,
}];
const P_PROVIDER_NAME: &[MihomoParam] = &[MihomoParam {
    name: "provider",
    required: true,
    location: ParamLocation::Path,
    description: "Proxy provider name",
    json_value: false,
}];
const P_CONNECTION_ID: &[MihomoParam] = &[MihomoParam {
    name: "id",
    required: true,
    location: ParamLocation::Path,
    description: "Connection identifier",
    json_value: false,
}];
const P_BODY: &[MihomoParam] = &[MihomoParam {
    name: "body",
    required: true,
    location: ParamLocation::Body,
    description: "JSON request body",
    json_value: true,
}];
const P_DELAY: &[MihomoParam] = &[
    MihomoParam {
        name: "name",
        required: true,
        location: ParamLocation::Path,
        description: "Proxy name",
        json_value: false,
    },
    MihomoParam {
        name: "url",
        required: false,
        location: ParamLocation::Query,
        description: "Delay test URL",
        json_value: false,
    },
    MihomoParam {
        name: "timeout",
        required: false,
        location: ParamLocation::Query,
        description: "Delay test timeout in milliseconds",
        json_value: false,
    },
];
const P_SELECT: &[MihomoParam] = &[
    MihomoParam {
        name: "name",
        required: true,
        location: ParamLocation::Path,
        description: "Proxy group name",
        json_value: false,
    },
    MihomoParam {
        name: "proxy",
        required: true,
        location: ParamLocation::Body,
        description: "Selected proxy node name",
        json_value: false,
    },
];
const P_PROVIDER_PROXY: &[MihomoParam] = &[
    MihomoParam {
        name: "provider",
        required: true,
        location: ParamLocation::Path,
        description: "Proxy provider name",
        json_value: false,
    },
    MihomoParam {
        name: "proxy",
        required: true,
        location: ParamLocation::Path,
        description: "Proxy name inside the provider",
        json_value: false,
    },
    MihomoParam {
        name: "url",
        required: false,
        location: ParamLocation::Query,
        description: "Delay test URL",
        json_value: false,
    },
    MihomoParam {
        name: "timeout",
        required: false,
        location: ParamLocation::Query,
        description: "Delay test timeout in milliseconds",
        json_value: false,
    },
];
const P_GEOIP_UPDATE: &[MihomoParam] = &[MihomoParam {
    name: "name",
    required: false,
    location: ParamLocation::Query,
    description: "GeoIP database name",
    json_value: false,
}];
const P_NO_PARAMS: &[MihomoParam] = &[];

pub const MIHOMO_ACTIONS: &[MihomoAction] = &[
    MihomoAction {
        name: "version",
        description: "Get mihomo core version",
        method: "GET",
        path: "/version",
        params: P_NO_PARAMS,
    },
    MihomoAction {
        name: "configs_get",
        description: "Get mihomo configs",
        method: "GET",
        path: "/configs",
        params: P_NO_PARAMS,
    },
    MihomoAction {
        name: "configs_patch",
        description: "Patch mihomo configs",
        method: "PATCH",
        path: "/configs",
        params: P_BODY,
    },
    MihomoAction {
        name: "configs_reload",
        description: "Reload mihomo configuration",
        method: "POST",
        path: "/configs/reload",
        params: P_NO_PARAMS,
    },
    MihomoAction {
        name: "rules",
        description: "Get mihomo rules",
        method: "GET",
        path: "/rules",
        params: P_NO_PARAMS,
    },
    MihomoAction {
        name: "rule_providers",
        description: "Get rule providers",
        method: "GET",
        path: "/rule-providers",
        params: P_NO_PARAMS,
    },
    MihomoAction {
        name: "rule_provider_update",
        description: "Update a rule provider",
        method: "PUT",
        path: "/rule-providers/{name}",
        params: P_RULE_NAME,
    },
    MihomoAction {
        name: "connections",
        description: "Get active connections",
        method: "GET",
        path: "/connections",
        params: P_NO_PARAMS,
    },
    MihomoAction {
        name: "connection_close",
        description: "Close a connection",
        method: "DELETE",
        path: "/connections/{id}",
        params: P_CONNECTION_ID,
    },
    MihomoAction {
        name: "connections_close_all",
        description: "Close all connections",
        method: "DELETE",
        path: "/connections",
        params: P_NO_PARAMS,
    },
    MihomoAction {
        name: "proxies",
        description: "Get all proxies and groups",
        method: "GET",
        path: "/proxies",
        params: P_NO_PARAMS,
    },
    MihomoAction {
        name: "proxy_get",
        description: "Get one proxy",
        method: "GET",
        path: "/proxies/{name}",
        params: P_PROXY_NAME,
    },
    MihomoAction {
        name: "proxy_select",
        description: "Select a proxy node in a group",
        method: "PUT",
        path: "/proxies/{name}",
        params: P_SELECT,
    },
    MihomoAction {
        name: "proxy_delay",
        description: "Test proxy delay",
        method: "GET",
        path: "/proxies/{name}/delay",
        params: P_DELAY,
    },
    MihomoAction {
        name: "proxy_healthcheck",
        description: "Run proxy healthcheck",
        method: "GET",
        path: "/proxies/{name}/healthcheck",
        params: P_PROXY_NAME,
    },
    MihomoAction {
        name: "group_delay",
        description: "Test proxy group delay",
        method: "GET",
        path: "/group/{name}/delay",
        params: P_DELAY,
    },
    MihomoAction {
        name: "proxy_providers",
        description: "Get proxy providers",
        method: "GET",
        path: "/providers/proxies",
        params: P_NO_PARAMS,
    },
    MihomoAction {
        name: "proxy_provider_update",
        description: "Update a proxy provider",
        method: "PUT",
        path: "/providers/proxies/{provider}",
        params: P_PROVIDER_NAME,
    },
    MihomoAction {
        name: "proxy_provider_delay",
        description: "Test delay of a proxy inside a provider",
        method: "GET",
        path: "/providers/proxies/{provider}/{proxy}/delay",
        params: P_PROVIDER_PROXY,
    },
    MihomoAction {
        name: "proxy_provider_healthcheck",
        description: "Run healthcheck of a proxy inside a provider",
        method: "GET",
        path: "/providers/proxies/{provider}/{proxy}/healthcheck",
        params: P_PROVIDER_PROXY,
    },
    MihomoAction {
        name: "geoip",
        description: "Get GeoIP database info",
        method: "GET",
        path: "/geoip",
        params: P_NO_PARAMS,
    },
    MihomoAction {
        name: "geoip_update",
        description: "Update GeoIP database",
        method: "POST",
        path: "/geoip/update",
        params: P_GEOIP_UPDATE,
    },
];

pub fn action_by_name(name: &str) -> Result<&'static MihomoAction> {
    MIHOMO_ACTIONS
        .iter()
        .find(|action| action.name == name)
        .with_context(|| format!("unknown mihomo action: {name}"))
}

pub fn cli_commands() -> Vec<Command> {
    MIHOMO_ACTIONS
        .iter()
        .map(|action| {
            let mut cmd = Command::new(kebab_case(action.name)).about(action.description);
            for param in action.params {
                let mut arg = Arg::new(param.name).help(param.description).required(param.required);
                if param.location == ParamLocation::Path {
                    arg = arg.value_parser(value_parser!(String));
                } else {
                    arg = arg.long(kebab_case(param.name)).value_parser(value_parser!(String));
                }
                cmd = cmd.arg(arg);
            }
            cmd
        })
        .collect()
}

pub fn execution(sub: &ArgMatches, globals: &GlobalOptions) -> Result<Option<Execution>> {
    let Some((name, args)) = sub.subcommand() else {
        return Ok(None);
    };
    if name == "request" {
        let method = args.get_one::<String>("method").context("missing method")?;
        let path = args.get_one::<String>("path").context("missing path")?;
        let body = match args.get_one::<String>("body") {
            Some(raw) => Some(serde_json::from_str(raw).context("--body must be valid JSON")?),
            None => None,
        };
        let execution = Execution::RawMihomo {
            method: method.to_ascii_uppercase(),
            path: path.clone(),
            body,
        };
        return Ok(Some(merge_overrides(execution, globals)?));
    }
    let action = action_by_name(name)?;
    let mut values = BTreeMap::new();
    for param in action.params {
        let raw = args.get_one::<String>(param.name);
        let value = match (param.json_value, raw) {
            (true, Some(text)) => {
                Some(serde_json::from_str(text).with_context(|| format!("{} must be valid JSON", param.name))?)
            }
            (false, Some(text)) => Some(json!(text)),
            (_, None) => None,
        };
        if let Some(value) = value {
            values.insert(param.name.to_owned(), value);
        }
    }
    let execution = Execution::Mihomo {
        action,
        args: Value::Object(values.into_iter().collect()),
    };
    Ok(Some(merge_overrides(execution, globals)?))
}

pub async fn execute_action(client: &MihomoClient, action: &MihomoAction, args: &Value) -> Result<Value> {
    let map = args.as_object().context("mihomo arguments must be an object")?;
    let mut path = action.path.to_owned();
    let mut query = Vec::new();
    let mut body = None;
    for param in action.params {
        let value = map.get(param.name);
        if param.required && value.is_none() {
            bail!("missing required argument `{}`", param.name);
        }
        let Some(value) = value else {
            continue;
        };
        match param.location {
            ParamLocation::Path => {
                let text = value.as_str().context("path argument must be a string")?;
                let placeholder = format!("{{{}}}", param.name);
                path = path.replace(&placeholder, &encode_segment(text));
            }
            ParamLocation::Query => {
                let text = value_to_string(value);
                query.push(format!("{}={}", param.name, encode_segment(&text)));
            }
            ParamLocation::Body => {
                body = Some(if param.json_value {
                    value.clone()
                } else {
                    json!({ param.name: value })
                });
            }
        }
    }
    if !query.is_empty() {
        path.push('?');
        path.push_str(&query.join("&"));
    }
    client.request(action.method, &path, body).await
}

enum Transport {
    Http {
        base_url: String,
        http: Client,
    },
    #[cfg(unix)]
    Unix {
        path: PathBuf,
    },
    Pipe {
        path: String,
    },
}

pub struct MihomoClient {
    transport: Transport,
    secret: Option<String>,
    timeout: Duration,
}

impl MihomoClient {
    pub async fn connect(bridge: &BridgeClient, globals: &GlobalOptions) -> Result<Self> {
        let info = match globals.mihomo_server.as_deref() {
            Some(server) => ClashInfo {
                server: server.to_owned(),
                secret: None,
            },
            None => bridge.clash_info().await?,
        };
        let secret = globals
            .mihomo_secret
            .clone()
            .or(info.secret)
            .filter(|value| !value.is_empty());
        let timeout = Duration::from_secs(globals.timeout_secs.unwrap_or(30));
        let transport = classify_server(&info.server, timeout)?;
        Ok(Self {
            transport,
            secret,
            timeout,
        })
    }

    pub async fn request(&self, method: &str, path: &str, body: Option<Value>) -> Result<Value> {
        match &self.transport {
            Transport::Http { base_url, http } => {
                let verb =
                    Method::from_bytes(method.as_bytes()).with_context(|| format!("invalid HTTP method: {method}"))?;
                let mut request = http.request(verb, format!("{base_url}{path}"));
                if let Some(secret) = &self.secret {
                    request = request.bearer_auth(secret);
                }
                if let Some(body) = body {
                    request = request.json(&body);
                }
                let response = request.send().await.context("mihomo HTTP request failed")?;
                let status = response.status();
                let text = response.text().await.context("failed to read mihomo response")?;
                parse_response(status.as_u16(), &text)
            }
            #[cfg(unix)]
            Transport::Unix { path: socket_path } => {
                let raw = build_raw_request(method, path, &self.secret, body.as_ref())?;
                let mut stream = tokio::net::UnixStream::connect(socket_path)
                    .await
                    .with_context(|| format!("failed to connect to unix socket {}", socket_path.display()))?;
                use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
                stream
                    .write_all(&raw)
                    .await
                    .context("failed to write unix socket request")?;
                stream.flush().await.context("failed to flush unix socket request")?;
                let mut buffer = Vec::new();
                stream
                    .read_to_end(&mut buffer)
                    .await
                    .context("failed to read unix socket response")?;
                parse_raw_response(&buffer)
            }
            Transport::Pipe { path } => {
                let raw = build_raw_request(method, path, &self.secret, body.as_ref())?;
                let path = path.clone();
                let buffer = tokio::task::spawn_blocking(move || -> Result<Vec<u8>> {
                    use std::io::{Read as _, Write as _};
                    let mut file = std::fs::OpenOptions::new()
                        .read(true)
                        .write(true)
                        .open(&path)
                        .with_context(|| format!("failed to open named pipe {path}"))?;
                    file.write_all(&raw).context("failed to write named pipe request")?;
                    file.flush().context("failed to flush named pipe request")?;
                    let mut buffer = Vec::new();
                    file.read_to_end(&mut buffer)
                        .context("failed to read named pipe response")?;
                    Ok(buffer)
                })
                .await
                .context("named pipe task failed")??;
                parse_raw_response(&buffer)
            }
        }
    }

    pub const fn timeout(&self) -> Duration {
        self.timeout
    }
}

fn classify_server(server: &str, timeout: Duration) -> Result<Transport> {
    let trimmed = server.trim();
    if trimmed.is_empty() {
        bail!("mihomo external controller address is empty");
    }
    #[cfg(unix)]
    if let Some(path) = trimmed
        .strip_prefix("unix://")
        .or_else(|| trimmed.starts_with('/').then_some(trimmed))
    {
        return Ok(Transport::Unix {
            path: PathBuf::from(path),
        });
    }
    #[cfg(not(unix))]
    if trimmed.starts_with("unix://") {
        bail!("unix sockets are not supported on this platform");
    }
    if trimmed.contains(r"\\.\pipe\") || trimmed.contains("//./pipe/") {
        return Ok(Transport::Pipe {
            path: trimmed.replace("//./pipe/", r"\\.\pipe\"),
        });
    }
    let base_url = if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        trimmed.trim_end_matches('/').to_owned()
    } else {
        format!("http://{trimmed}")
    };
    let http = Client::builder().no_proxy().timeout(timeout).build()?;
    Ok(Transport::Http { base_url, http })
}

fn build_raw_request(method: &str, path: &str, secret: &Option<String>, body: Option<&Value>) -> Result<Vec<u8>> {
    let mut request = format!("{method} {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n");
    if let Some(secret) = secret {
        request.push_str(&format!("Authorization: Bearer {secret}\r\n"));
    }
    let payload = match body {
        Some(value) => serde_json::to_vec(value).context("failed to serialize request body")?,
        None => Vec::new(),
    };
    if !payload.is_empty() {
        request.push_str("Content-Type: application/json\r\n");
        request.push_str(&format!("Content-Length: {}\r\n", payload.len()));
    }
    request.push_str("\r\n");
    let mut bytes = request.into_bytes();
    bytes.extend_from_slice(&payload);
    Ok(bytes)
}

fn parse_raw_response(buffer: &[u8]) -> Result<Value> {
    let separator = buffer
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .context("malformed raw HTTP response")?;
    let headers = std::str::from_utf8(&buffer[..separator]).context("invalid raw HTTP response headers")?;
    let mut lines = headers.split("\r\n");
    let status_line = lines.next().context("empty raw HTTP response")?;
    let status = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|code| code.parse::<u16>().ok())
        .context("invalid raw HTTP status line")?;
    let chunked = lines.any(|line| line.to_ascii_lowercase().contains("transfer-encoding: chunked"));
    let mut body = buffer[separator + 4..].to_vec();
    if chunked {
        body = decode_chunked(&body)?;
    }
    let text = String::from_utf8(body).context("invalid raw HTTP response body")?;
    parse_response(status, &text)
}

fn decode_chunked(body: &[u8]) -> Result<Vec<u8>> {
    let mut output = Vec::new();
    let mut cursor = 0;
    loop {
        let end = body[cursor..]
            .windows(2)
            .position(|window| window == b"\r\n")
            .context("malformed chunk size")?
            + cursor;
        let size_line = std::str::from_utf8(&body[cursor..end])
            .context("invalid chunk size encoding")?
            .split(';')
            .next()
            .unwrap_or_default()
            .trim();
        let size = usize::from_str_radix(size_line, 16).context("invalid chunk size")?;
        cursor = end + 2;
        if size == 0 {
            return Ok(output);
        }
        let chunk_end = cursor + size;
        if chunk_end > body.len() {
            bail!("truncated chunk body");
        }
        output.extend_from_slice(&body[cursor..chunk_end]);
        cursor = chunk_end + 2;
    }
}

fn parse_response(status: u16, text: &str) -> Result<Value> {
    if status >= 400 {
        bail!("mihomo returned HTTP {status}: {text}");
    }
    if text.trim().is_empty() || status == StatusCode::NO_CONTENT.as_u16() {
        return Ok(Value::Null);
    }
    Ok(serde_json::from_str(text).unwrap_or_else(|_| Value::String(text.to_owned())))
}

fn value_to_string(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn encode_segment(input: &str) -> String {
    let mut encoded = String::with_capacity(input.len());
    for ch in input.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.' | '~') {
            encoded.push(ch);
        } else {
            for byte in ch.to_string().as_bytes() {
                encoded.push_str(&format!("%{byte:02X}"));
            }
        }
    }
    encoded
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raw_request_and_chunked_response() -> Result<()> {
        let request = build_raw_request("GET", "/version", &Some("secret".to_owned()), None)?;
        let text = String::from_utf8(request)?;
        assert!(text.contains("Authorization: Bearer secret\r\n"));
        assert!(text.ends_with("\r\n\r\n"));

        let raw = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n0\r\n\r\n";
        let value = parse_raw_response(raw)?;
        assert_eq!(value, json!("hello"));
        Ok(())
    }

    #[test]
    fn classify_server_formats() {
        assert!(matches!(
            classify_server("127.0.0.1:9097", Duration::from_secs(1)),
            Ok(Transport::Http { .. })
        ));
        #[cfg(unix)]
        assert!(matches!(
            classify_server("unix:///tmp/verge.sock", Duration::from_secs(1)),
            Ok(Transport::Unix { .. })
        ));
        assert!(matches!(
            classify_server(r"\\.\pipe\verge-mihomo", Duration::from_secs(1)),
            Ok(Transport::Pipe { .. })
        ));
    }
}
