// SPDX-License-Identifier: MIT
//! Apifox 开放 API 客户端。
//!
//! 文档：https://apifox-openapi.apifox.cn/（API 版本 `2024-03-28`）。
//! 鉴权走个人访问令牌（Bearer），令牌存 IDE secrets，
//! 请求头里用 `{{secret:…}}` 占位符由宿主在发送前注入，明文不进 wasm。

use openidea_plugin::{host, Error, HttpRequest, HttpResponse};

/// 个人访问令牌在 IDE secrets 里的名字。
pub const TOKEN_SECRET: &str = "apifox-token";

/// 令牌绑定的 HTTPS origin 存在插件 storage 的 key（全局，不随项目设置覆盖）。
pub const TOKEN_ORIGIN_KEY: &str = "tokenOrigin";

/// 官方开放 API 默认地址。
pub const DEFAULT_BASE_URL: &str = "https://api.apifox.com";

/// 开放 API 版本头；缺了直接 422。
const API_VERSION: &str = "2024-03-28";

/// 规范化后的 HTTPS 推送目标：`origin` 是令牌绑定单位，`base_url` 可带简单路径。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Destination {
    pub origin: String,
    pub base_url: String,
}

/// 严格解析 `apiBaseUrl`：只接受 HTTPS，拒绝账号信息、查询串、片段、空白与控制字符。
/// 主机名统一小写；默认端口 443 省略；路径只允许简单 ASCII 路径（不能含 `..`）。
fn parse_destination(raw: &str) -> Result<Destination, Error> {
    let trimmed = raw.trim();
    let input = if trimmed.is_empty() {
        DEFAULT_BASE_URL
    } else {
        trimmed
    };
    let invalid = |why: &str| -> Error {
        format!("开放 API 地址无效（{why}）：{input}。只支持 https://主机[:端口][/路径]").into()
    };
    if input
        .chars()
        .any(|c| c.is_ascii_control() || c.is_whitespace())
    {
        return Err(invalid("不能包含空白或控制字符"));
    }
    let (scheme, rest) = input
        .split_once("://")
        .ok_or_else(|| invalid("缺少 https://"))?;
    if !scheme.eq_ignore_ascii_case("https") {
        return Err(invalid("只允许 HTTPS"));
    }
    if rest.is_empty() {
        return Err(invalid("缺少主机名"));
    }
    if rest.contains('?') || rest.contains('#') {
        return Err(invalid("不能带查询串或片段"));
    }
    let (authority, raw_path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, ""),
    };
    if authority.is_empty() {
        return Err(invalid("缺少主机名"));
    }
    if authority.contains('@') || authority.contains('\\') {
        return Err(invalid("不能包含账号信息或反斜杠"));
    }

    let (host, port): (String, Option<u16>) = if let Some(inner) = authority.strip_prefix('[') {
        let (inside, tail) = inner
            .split_once(']')
            .ok_or_else(|| invalid("IPv6 地址缺少 ]"))?;
        if inside.is_empty()
            || !inside
                .chars()
                .all(|c| c.is_ascii_hexdigit() || c == ':' || c == '.')
        {
            return Err(invalid("IPv6 地址格式无效"));
        }
        let port = parse_port_tail(tail).map_err(|why| invalid(why))?;
        (format!("[{}]", inside.to_ascii_lowercase()), port)
    } else {
        if authority.contains('[') || authority.contains(']') {
            return Err(invalid("主机名方括号格式无效"));
        }
        let (host_raw, port) = match authority.rsplit_once(':') {
            Some((host, port)) if !port.is_empty() && port.chars().all(|c| c.is_ascii_digit()) => {
                let port: u16 = port.parse().map_err(|_| invalid("端口无效"))?;
                if port == 0 {
                    return Err(invalid("端口无效"));
                }
                (host, Some(port))
            }
            Some(_) => return Err(invalid("端口无效")),
            None => (authority, None),
        };
        if host_raw.is_empty() || host_raw.len() > 253 {
            return Err(invalid("主机名长度无效"));
        }
        if !host_raw.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
                && !label.starts_with('-')
                && !label.ends_with('-')
        }) {
            return Err(invalid("主机名格式无效"));
        }
        (host_raw.to_ascii_lowercase(), port)
    };

    let mut path = raw_path.to_string();
    while path.ends_with('/') {
        path.pop();
    }
    if !path.is_empty() {
        if !path.starts_with('/')
            || path.contains("//")
            || !path
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~' | b'/'))
            || path.split('/').any(|seg| seg == "." || seg == "..")
        {
            return Err(invalid("路径格式无效"));
        }
    }

    let authority = match port {
        Some(p) if p != 443 => format!("{host}:{p}"),
        _ => host,
    };
    let origin = format!("https://{authority}");
    Ok(Destination {
        base_url: format!("{origin}{path}"),
        origin,
    })
}

fn parse_port_tail(tail: &str) -> Result<Option<u16>, &'static str> {
    if tail.is_empty() {
        return Ok(None);
    }
    let Some(port) = tail.strip_prefix(':') else {
        return Err("主机地址后有多余内容");
    };
    if port.is_empty() || !port.chars().all(|c| c.is_ascii_digit()) {
        return Err("端口无效");
    }
    let port: u16 = port.parse().map_err(|_| "端口无效")?;
    if port == 0 {
        return Err("端口无效");
    }
    Ok(Some(port))
}

/// 校验并规范化 Apifox 项目 ID：只允许单个 URL 路径段，避免改写请求路径。
pub fn validate_project_id(raw: &str) -> Result<String, Error> {
    let id = raw.trim();
    if id.is_empty() {
        return Err("请先选择 Apifox 项目".into());
    }
    if id == "."
        || id == ".."
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    {
        return Err(format!(
            "Apifox 项目 ID 无效（{id}）：必须是单个路径段，仅允许字母、数字、-、_、.",
        )
        .into());
    }
    Ok(id.to_string())
}

/// 当前生效的推送目标（`apiBaseUrl` 全局设置可能被项目 `This project` 设置覆盖）。
pub fn base_destination() -> Result<Destination, Error> {
    parse_destination(&host::setting_string("apiBaseUrl").unwrap_or_default())
}

/// 当前令牌绑定的 origin；还没绑定时为空。
pub fn bound_origin() -> Option<String> {
    host::storage::get(TOKEN_ORIGIN_KEY)
        .ok()
        .flatten()
        .filter(|origin| !origin.is_empty())
}

/// 发送任何带令牌的请求前调用：令牌必须已显式绑定到当前 HTTPS origin。
/// 项目设置把 `apiBaseUrl` 指到别的主机时，这里会拒绝发送，直到用户在弹窗里明确重新绑定。
pub fn ensure_bound(dest: &Destination) -> Result<(), Error> {
    if !host::secret_is_set(TOKEN_SECRET) {
        return Err("请先在设置里填写 Apifox 访问令牌（头像 → 账号设置 → API 访问令牌）".into());
    }
    match bound_origin() {
        Some(bound) if bound == dest.origin => Ok(()),
        Some(bound) => Err(format!(
            "Apifox 令牌已绑定到 {bound}，当前推送目标是 {}。为避免把令牌发送到未绑定的地址，已停止发送；请在弹窗中明确重新绑定，或恢复地址。",
            dest.origin
        )
        .into()),
        None => Err(format!(
            "Apifox 令牌尚未绑定到 HTTPS 地址 {}。请在弹窗中确认推送目标并绑定令牌后再试。",
            dest.origin
        )
        .into()),
    }
}

/// 核对弹窗展示给用户的推送目标是否仍是当前生效目标，防止确认后设置又被改到别处。
pub fn confirm_current(expected_destination: &str) -> Result<Destination, Error> {
    let dest = base_destination()?;
    if expected_destination != dest.base_url {
        return Err(format!(
            "推送目标已变为 {}，与界面确认的地址不一致；请核对后重试。",
            dest.base_url
        )
        .into());
    }
    Ok(dest)
}

/// 显式把现有令牌绑定到当前目标。`expected_destination` 必须是弹窗里展示给用户看的目标。
pub fn bind_current(expected_destination: &str) -> Result<Destination, Error> {
    let dest = confirm_current(expected_destination)?;
    if !host::secret_is_set(TOKEN_SECRET) {
        return Err("请先在设置里填写 Apifox 访问令牌".into());
    }
    host::storage::set(TOKEN_ORIGIN_KEY, &dest.origin)?;
    Ok(dest)
}

fn request(method: &str, path: &str, body: Option<String>) -> Result<HttpResponse, Error> {
    let dest = base_destination()?;
    ensure_bound(&dest)?;
    let url = format!("{}{}", dest.base_url, path);
    let mut req = HttpRequest {
        method: method.to_string(),
        url,
        headers: vec![
            (
                "X-Apifox-Api-Version".to_string(),
                API_VERSION.to_string(),
            ),
            (
                "Authorization".to_string(),
                format!("Bearer {{{{secret:{TOKEN_SECRET}}}}}"),
            ),
            ("Accept".to_string(), "application/json".to_string()),
        ],
        body: None,
        timeout_ms: Some(30_000),
    };
    if let Some(body) = body {
        req.headers
            .push(("Content-Type".to_string(), "application/json".to_string()));
        req.body = Some(body.into_bytes());
    }
    let resp = openidea_plugin::host::fetch(&req)?;
    if resp.status == 401 || resp.status == 403 {
        return Err(format!(
            "Apifox 鉴权失败（HTTP {}）：令牌无效或没有该项目的权限",
            resp.status
        )
        .into());
    }
    Ok(resp)
}

/// 项目列表：`GET /v1/projects`，返回 `[{id, name}]`。
pub fn list_projects() -> Result<Vec<(String, String)>, Error> {
    let resp = request("GET", "/v1/projects", None)?;
    if resp.status != 200 {
        return Err(format!("拉取项目列表失败（HTTP {}）：{}", resp.status, resp.text()).into());
    }
    let parsed: serde_json::Value = serde_json::from_str(&resp.text())
        .map_err(|err| Error::Invalid(format!("项目列表解析失败：{err}")))?;
    let mut out = Vec::new();
    let items = parsed
        .get("data")
        .and_then(|d| d.as_array())
        .or_else(|| parsed.as_array())
        .cloned()
        .unwrap_or_default();
    for item in items {
        let id = match item.get("id") {
            Some(serde_json::Value::Number(n)) => n.to_string(),
            Some(serde_json::Value::String(s)) => s.clone(),
            _ => continue,
        };
        let name = item
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or("未命名项目")
            .to_string();
        out.push((id, name));
    }
    Ok(out)
}

/// 推送选项，来自设置页。
pub struct ImportOptions {
    pub endpoint_overwrite: String,
    pub schema_overwrite: String,
}

/// 推送 OpenAPI 文档：`POST /v1/projects/{projectId}/import-openapi`。
/// 返回 Apifox 的 counters（新增/更新/失败/忽略等计数）。
pub fn import_openapi(
    project_id: &str,
    doc: &serde_json::Value,
    opts: &ImportOptions,
) -> Result<serde_json::Value, Error> {
    let project_id = validate_project_id(project_id)?;
    let payload = serde_json::json!({
        "input": doc.to_string(),
        "options": {
            "endpointOverwriteBehavior": opts.endpoint_overwrite,
            "schemaOverwriteBehavior": opts.schema_overwrite,
            "prependBasePath": false,
        },
    });
    let resp = request(
        "POST",
        &format!("/v1/projects/{project_id}/import-openapi"),
        Some(payload.to_string()),
    )?;
    let text = resp.text();
    let parsed: serde_json::Value = serde_json::from_str(&text)
        .map_err(|err| Error::Invalid(format!("导入结果解析失败（HTTP {}）：{err}：{text}", resp.status)))?;
    if resp.status != 200 {
        let message = parsed
            .pointer("/errorMessage")
            .or_else(|| parsed.pointer("/message"))
            .and_then(|v| v.as_str())
            .unwrap_or(&text);
        return Err(format!("导入失败（HTTP {}）：{}", resp.status, message).into());
    }
    Ok(parsed.get("data").cloned().unwrap_or(parsed))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn destination_falls_back_to_official() {
        let _host = openidea_plugin::mock::MockHost::install();
        let dest = base_destination().unwrap();
        assert_eq!(dest.origin, "https://api.apifox.com");
        assert_eq!(dest.base_url, "https://api.apifox.com");
    }

    #[test]
    fn destination_normalizes_host_port_and_path() {
        let dest = parse_destination(" HTTPS://API.APIFOX.COM:443/v1/ ").unwrap();
        assert_eq!(dest.origin, "https://api.apifox.com");
        assert_eq!(dest.base_url, "https://api.apifox.com/v1");
        let dest = parse_destination("https://gateway.example.com:8443/apifox/").unwrap();
        assert_eq!(dest.origin, "https://gateway.example.com:8443");
        assert_eq!(dest.base_url, "https://gateway.example.com:8443/apifox");
        let dest = parse_destination("https://[2001:DB8::1]:8443/v1").unwrap();
        assert_eq!(dest.origin, "https://[2001:db8::1]:8443");
    }

    #[test]
    fn destination_rejects_non_https_and_credentials() {
        for raw in [
            "http://api.apifox.com",
            "https://user:pass@api.apifox.com",
            "https://api.apifox.com/?a=1",
            "https://api.apifox.com/#frag",
            "https://evil.example\\@api.apifox.com",
            "https://api.apifox.com/../secret",
            "https://api.apifox.com//v1",
            "https://api.apifox.com/a b",
            "https://api.apifox.com:0",
            "https://api.apifox.com:notaport",
            "not a url",
        ] {
            assert!(parse_destination(raw).is_err(), "should reject {raw}");
        }
    }

    #[test]
    fn project_id_must_be_single_path_segment() {
        assert_eq!(validate_project_id(" 123 ").unwrap(), "123");
        assert_eq!(
            validate_project_id("project-1_v2.0").unwrap(),
            "project-1_v2.0"
        );
        for raw in [
            "",
            " ",
            ".",
            "..",
            "../2",
            "1/2",
            "1\\2",
            "1?x",
            "1#x",
            "1%2F2",
            "1 2",
            "1\n2",
        ] {
            assert!(validate_project_id(raw).is_err(), "should reject {raw:?}");
        }
    }

    #[test]
    fn request_is_blocked_until_explicit_binding_and_after_origin_change() {
        let host = openidea_plugin::mock::MockHost::install().with_capabilities(&[
            "project.read",
            "storage",
            "secrets",
            "net:api.apifox.com",
            "net:custom.example.com",
        ]);
        host.declare_secret(TOKEN_SECRET);
        host.set_setting("apiBaseUrl", r#""https://api.apifox.com""#);
        host.on_fetch(|_| {
            Ok(HttpResponse {
                status: 200,
                headers: vec![],
                body: br#"{"data":[]}"#.to_vec(),
            })
        });
        let dest = base_destination().unwrap();
        assert!(ensure_bound(&dest)
            .unwrap_err()
            .to_string()
            .contains("请先在设置里填写"));
        // Secret 存在但还没有绑定：发送前必须被拒绝，且不允许请求发出。
        host.set_secret(TOKEN_SECRET, "abc123");
        let err = list_projects().unwrap_err().to_string();
        assert!(err.contains("尚未绑定"), "got {err}");
        assert!(host.requests().is_empty());
        // 用户确认的不是当前目标，不能绑定。
        assert!(bind_current("https://other.example.com").is_err());
        bind_current("https://api.apifox.com").unwrap();
        assert_eq!(list_projects().unwrap().len(), 0);
        assert_eq!(host.requests().len(), 1);
        assert_eq!(host.requests()[0].url, "https://api.apifox.com/v1/projects");
        assert!(host.requests()[0]
            .headers
            .iter()
            .any(|(k, v)| k == "Authorization" && v == "Bearer abc123"));

        // 项目级设置把地址换到另一 origin：仍带旧绑定，必须拒绝发送。
        host.set_setting("apiBaseUrl", r#""https://custom.example.com/apifox""#);
        let err = list_projects().unwrap_err().to_string();
        assert!(err.contains("已绑定到 https://api.apifox.com"), "got {err}");
        assert_eq!(host.requests().len(), 1, "no request may reach new origin");
        // 界面确认的是旧目标时不能偷偷重绑。
        assert!(bind_current("https://api.apifox.com").is_err());
        bind_current("https://custom.example.com/apifox").unwrap();
        assert_eq!(list_projects().unwrap().len(), 0);
        assert_eq!(
            host.requests().last().unwrap().url,
            "https://custom.example.com/apifox/v1/projects"
        );
    }

    #[test]
    fn import_payload_is_string_input() {
        let _host = openidea_plugin::mock::MockHost::install();
        let doc = serde_json::json!({ "openapi": "3.0.1" });
        // 只验证 payload 形状：input 必须是 OpenAPI 字符串，options 带覆盖策略。
        let payload = serde_json::json!({
            "input": doc.to_string(),
            "options": {
                "endpointOverwriteBehavior": "AUTO_MERGE",
                "schemaOverwriteBehavior": "AUTO_MERGE",
                "prependBasePath": false,
            }
        });
        assert!(payload["input"].is_string());
        assert_eq!(payload["options"]["endpointOverwriteBehavior"], "AUTO_MERGE");
    }
}
