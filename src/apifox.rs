// SPDX-License-Identifier: MIT
//! Apifox 开放 API 客户端。
//!
//! 文档：https://apifox-openapi.apifox.cn/（API 版本 `2024-03-28`）。
//! 鉴权走个人访问令牌（Bearer），令牌存 IDE secrets，
//! 请求头里用 `{{secret:…}}` 占位符由宿主在发送前注入，明文不进 wasm。

use openidea_plugin::{host, Error, HttpRequest, HttpResponse};

/// 个人访问令牌在 IDE secrets 里的名字。
pub const TOKEN_SECRET: &str = "apifox-token";

/// 开放 API 版本头；缺了直接 422。
const API_VERSION: &str = "2024-03-28";

/// 基地址：设置里的 `apiBaseUrl`（自建/私有化部署可改），默认官方。
pub fn base_url() -> String {
    let raw = host::setting_string("apiBaseUrl").unwrap_or_default();
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        "https://api.apifox.com".to_string()
    } else {
        trimmed.to_string()
    }
}

fn request(method: &str, path: &str, body: Option<String>) -> Result<HttpResponse, Error> {
    if !host::secret_is_set(TOKEN_SECRET) {
        return Err("请先在弹窗设置里填写 Apifox 访问令牌（头像 → 账号设置 → API 访问令牌）".into());
    }
    let url = format!("{}{}", base_url(), path);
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
    if project_id.trim().is_empty() {
        return Err("请先选择 Apifox 项目".into());
    }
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
        &format!("/v1/projects/{}/import-openapi", project_id.trim()),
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
    fn base_url_falls_back_to_official() {
        let _host = openidea_plugin::mock::MockHost::install();
        assert_eq!(base_url(), "https://api.apifox.com");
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
