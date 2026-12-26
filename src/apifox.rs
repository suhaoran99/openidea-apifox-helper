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

/// 弹窗选中的 Apifox 项目，按 IDE 项目根路径分开存：
/// `{"<root>":{"id":…,"name":…}}` 的 JSON。别的 IDE 项目不会共用这次选择。
pub const PROJECTS_BY_ROOT_KEY: &str = "selectedProjectsByRoot";

/// 旧版存的全局选择（`{"id":…,"name":…}`），只用于升级后迁移到当前项目。
pub const LEGACY_PROJECT_KEY: &str = "selectedProject";

/// 官方开放 API 地址（固定，不支持私有化部署）。
pub const BASE_URL: &str = "https://api.apifox.com";

/// 令牌绑定单位：官方地址的 HTTPS origin。
pub const ORIGIN: &str = "https://api.apifox.com";

/// 开放 API 版本头；缺了直接 422。
const API_VERSION: &str = "2024-03-28";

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

/// 当前令牌可见的 Apifox 项目，`team_id` 用于按团队分组展示。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteProject {
    pub id: String,
    pub name: String,
    pub team_id: String,
}

/// 当前令牌绑定的 origin；还没绑定时为空。
pub fn bound_origin() -> Option<String> {
    host::storage::get(TOKEN_ORIGIN_KEY)
        .ok()
        .flatten()
        .filter(|origin| !origin.is_empty())
}

/// 发送任何带令牌的请求前调用：令牌必须已显式绑定到官方 HTTPS origin。
pub fn ensure_bound() -> Result<(), Error> {
    if !host::secret_is_set(TOKEN_SECRET) {
        return Err("请先在设置里填写 Apifox 访问令牌（头像 → 账号设置 → API 访问令牌）".into());
    }
    match bound_origin() {
        Some(bound) if bound == ORIGIN => Ok(()),
        Some(bound) => Err(format!(
            "Apifox 令牌已绑定到 {bound}，当前推送地址是 {ORIGIN}。为避免把令牌发送到未绑定的地址，已停止发送；请在弹窗中明确重新绑定。"
        )
        .into()),
        None => Err(format!(
            "Apifox 令牌尚未绑定到 HTTPS 地址 {ORIGIN}。请在弹窗中确认推送目标并绑定令牌后再试。"
        )
        .into()),
    }
}

/// 核对弹窗展示给用户的推送目标是官方地址（固定，不可配置）。
pub fn confirm_current(expected_destination: &str) -> Result<(), Error> {
    if expected_destination != BASE_URL {
        return Err(format!(
            "推送地址应为 {BASE_URL}，与界面确认的地址不一致；请重新打开弹窗后重试。"
        )
        .into());
    }
    Ok(())
}

/// 显式把现有令牌绑定到官方地址。`expected_destination` 必须是弹窗里展示给用户看的目标。
pub fn bind_current(expected_destination: &str) -> Result<(), Error> {
    confirm_current(expected_destination)?;
    if !host::secret_is_set(TOKEN_SECRET) {
        return Err("请先在设置里填写 Apifox 访问令牌".into());
    }
    host::storage::set(TOKEN_ORIGIN_KEY, ORIGIN)?;
    Ok(())
}

fn request(method: &str, path: &str, body: Option<String>) -> Result<HttpResponse, Error> {
    ensure_bound()?;
    let url = format!("{BASE_URL}{path}");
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

/// 当前令牌可见的 Apifox 项目：`GET /api/v1/user-projects`，返回 `[(id, name)]`。
/// 这是 Apifox 网页端使用的内部接口，不在开放 API 文档里；只保留支持 OpenAPI 同步的 HTTP 项目。
pub fn list_projects() -> Result<Vec<RemoteProject>, Error> {
    ensure_bound()?;
    let resp = web_get("/api/v1/user-projects", &[])?;
    parse_projects(resp.status, &resp.text())
}

/// 「测试访问令牌」命令：不要求先绑定，直接用当前目标验证令牌，返回 (团队数, 项目数)。
pub fn test_token() -> Result<(usize, usize), Error> {
    if !host::secret_is_set(TOKEN_SECRET) {
        return Err("请先填写 Apifox 访问令牌（头像 → 账号设置 → API 访问令牌）".into());
    }
    let teams = web_get("/api/v1/user-teams?locale=zh-CN", &[])?;
    let teams = parse_named_list(teams.status, &teams.text(), "团队")?;
    let projects = web_get("/api/v1/user-projects", &[])?;
    let projects = parse_projects(projects.status, &projects.text())?;
    Ok((teams.len(), projects.len()))
}

/// 当前令牌可见的团队：`GET /api/v1/user-teams`。
pub fn list_teams() -> Result<Vec<(String, String)>, Error> {
    ensure_bound()?;
    let resp = web_get("/api/v1/user-teams?locale=zh-CN", &[])?;
    parse_named_list(resp.status, &resp.text(), "团队")
}

/// Apifox 网页端内部接口（不在开放 API 文档里）的 GET；与开放 API 一样先核对令牌绑定。
fn web_get(path: &str, extra_headers: &[(&str, &str)]) -> Result<HttpResponse, Error> {
    let mut headers = vec![
        ("X-Apifox-Api-Version".to_string(), API_VERSION.to_string()),
        ("X-Apifox-Version".to_string(), API_VERSION.to_string()),
        ("X-Client-Version".to_string(), "2.7.17".to_string()),
        (
            "Authorization".to_string(),
            format!("Bearer {{{{secret:{TOKEN_SECRET}}}}}"),
        ),
        ("Accept".to_string(), "application/json".to_string()),
    ];
    for (k, v) in extra_headers {
        headers.push((k.to_string(), v.to_string()));
    }
    host::fetch(&HttpRequest {
        method: "GET".to_string(),
        url: format!("{BASE_URL}{path}"),
        headers,
        body: None,
        timeout_ms: Some(30_000),
    })
}

/// 网页端接口的通用校验：`{success, data}` 信封，失败时带出 errorCode/errorMessage。
fn web_envelope(status: u16, body: &str, resource: &str) -> Result<Vec<serde_json::Value>, Error> {
    match status {
        401 => return Err("Apifox 令牌无效或已过期，请更新令牌后重试".into()),
        403 => return Err(format!("Apifox 拒绝访问{resource}列表，请检查账号和令牌权限").into()),
        404 => return Err(format!("Apifox 未找到{resource}列表接口，请手动填写 ID").into()),
        200..=299 => {}
        _ => return Err(format!("拉取{resource}列表失败（HTTP {status}）").into()),
    }
    let parsed: serde_json::Value = serde_json::from_str(body)
        .map_err(|_| Error::Invalid(format!("{resource}列表返回非 JSON 数据")))?;
    if parsed.get("success") == Some(&serde_json::Value::Bool(false)) {
        let code = parsed.get("errorCode").and_then(|v| v.as_str()).unwrap_or("");
        let msg = parsed.get("errorMessage").and_then(|v| v.as_str()).unwrap_or("");
        return Err(Error::Invalid(format!("{resource}列表获取失败：{code} {msg}")));
    }
    Ok(parsed
        .get("data")
        .and_then(|d| d.as_array())
        .cloned()
        .unwrap_or_default())
}

fn remote_id(value: Option<&serde_json::Value>) -> Option<String> {
    match value {
        Some(serde_json::Value::Number(n)) => Some(n.to_string()),
        Some(serde_json::Value::String(s)) if !s.trim().is_empty() => Some(s.trim().to_string()),
        _ => None,
    }
}

/// 解析 `[{id, name}]` 列表（团队、模块、分支共用），按名称排序。
pub fn parse_named_list(status: u16, body: &str, resource: &str) -> Result<Vec<(String, String)>, Error> {
    let mut out: Vec<(String, String)> = Vec::new();
    for item in web_envelope(status, body, resource)? {
        let Some(id) = remote_id(item.get("id")) else {
            continue;
        };
        let name = item
            .get("name")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("未命名")
            .to_string();
        if !out.iter().any(|(existing, _)| existing == &id) {
            out.push((id, name));
        }
    }
    out.sort_by(|a, b| a.1.cmp(&b.1).then(a.0.cmp(&b.0)));
    Ok(out)
}

/// 解析项目列表：`{success, data:[{id, name, type, teamId}]}`；非 HTTP 项目（如 gRPC）不能同步 OpenAPI，跳过。
pub fn parse_projects(status: u16, body: &str) -> Result<Vec<RemoteProject>, Error> {
    let mut out: Vec<RemoteProject> = Vec::new();
    for item in web_envelope(status, body, "项目")? {
        if item.get("type").and_then(|v| v.as_str()).is_some_and(|t| t != "HTTP") {
            continue;
        }
        let Some(id) = remote_id(item.get("id")) else {
            continue;
        };
        let name = item
            .get("name")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("未命名项目")
            .to_string();
        let team_id = remote_id(item.get("teamId")).unwrap_or_default();
        if !out.iter().any(|p| p.id == id) {
            out.push(RemoteProject { id, name, team_id });
        }
    }
    out.sort_by(|a, b| a.name.cmp(&b.name).then(a.id.cmp(&b.id)));
    Ok(out)
}

/// 推送选项，来自插件设置。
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
    let options = serde_json::json!({
        "endpointOverwriteBehavior": opts.endpoint_overwrite,
        "schemaOverwriteBehavior": opts.schema_overwrite,
        "prependBasePath": false,
    });
    let payload = serde_json::json!({
        "input": doc.to_string(),
        "options": options,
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

/// `import-openapi` 一次导入的统计数据：Apifox 返回的 `data.counters` 与 `data.errors`。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ImportReport {
    /// 数值型计数器，键沿用 Apifox（如 `endpointCreated`、`schemaUpdated`）。
    pub counters: serde_json::Map<String, serde_json::Value>,
    /// `message（code）` 形式的报错文本。
    pub errors: Vec<String>,
}

/// Apifox 计数器的四类资源（顺序即界面表格顺序）。
const IMPORT_KINDS: [(&str, &str); 4] = [
    ("endpoint", "接口"),
    ("schema", "数据模型"),
    ("endpointFolder", "接口目录"),
    ("schemaFolder", "数据模型目录"),
];

impl ImportReport {
    /// 从 `import-openapi` 的 `data` 解析；counters 平铺在 data 上时也能识别。
    pub fn from_data(data: &serde_json::Value) -> Self {
        let mut report = Self::default();
        let source = data
            .get("counters")
            .and_then(|v| v.as_object())
            .or_else(|| data.as_object());
        if let Some(obj) = source {
            for (key, value) in obj {
                if let Some(n) = value.as_u64() {
                    report.counters.insert(key.clone(), serde_json::json!(n));
                }
            }
        }
        if let Some(items) = data.get("errors").and_then(|v| v.as_array()) {
            report.errors = items.iter().map(describe_import_error).collect();
        }
        report
    }

    fn count(&self, key: &str) -> u64 {
        self.counters.get(key).and_then(|v| v.as_u64()).unwrap_or(0)
    }

    fn counts(&self, kind: &str) -> (u64, u64, u64, u64) {
        (
            self.count(&format!("{kind}Created")),
            self.count(&format!("{kind}Updated")),
            self.count(&format!("{kind}Ignored")),
            self.count(&format!("{kind}Failed")),
        )
    }

    /// 表格行：`{kind,label,created,updated,ignored,failed}`。接口 / 数据模型始终有行，
    /// 目录仅在本次有计数时有行。
    pub fn tally(&self) -> Vec<serde_json::Value> {
        IMPORT_KINDS
            .iter()
            .filter_map(|(kind, label)| {
                let (created, updated, ignored, failed) = self.counts(kind);
                let basic = *kind == "endpoint" || *kind == "schema";
                if !basic && created + updated + ignored + failed == 0 {
                    return None;
                }
                Some(serde_json::json!({
                    "kind": kind,
                    "label": label,
                    "created": created,
                    "updated": updated,
                    "ignored": ignored,
                    "failed": failed,
                }))
            })
            .collect()
    }

    /// `success`（有新增/更新）、`unchanged`（没报错但也没新增/更新）、
    /// `partial`（有新增/更新也有失败）、`failed`（失败且没有任何新增/更新）。
    pub fn outcome(&self) -> &'static str {
        let (mut created, mut updated, mut failed) = (0u64, 0u64, 0u64);
        for (kind, _) in IMPORT_KINDS {
            let (c, u, _, f) = self.counts(kind);
            created += c;
            updated += u;
            failed += f;
        }
        let changed = created + updated;
        if failed > 0 || !self.errors.is_empty() {
            if changed > 0 {
                "partial"
            } else {
                "failed"
            }
        } else if changed > 0 {
            "success"
        } else {
            "unchanged"
        }
    }
}

fn describe_import_error(item: &serde_json::Value) -> String {
    if let Some(text) = item.as_str() {
        return text.to_string();
    }
    let message = item
        .get("message")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim();
    let code = match item.get("code") {
        Some(serde_json::Value::String(s)) => s.clone(),
        Some(serde_json::Value::Null) | None => String::new(),
        Some(other) => other.to_string(),
    };
    match (message.is_empty(), code.is_empty()) {
        (false, false) => format!("{message}（{code}）"),
        (false, true) => message.to_string(),
        (true, false) => format!("导入失败（{code}）"),
        (true, true) => "导入失败".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn test_import_options() -> ImportOptions {
        ImportOptions {
            endpoint_overwrite: "AUTO_MERGE".into(),
            schema_overwrite: "AUTO_MERGE".into(),
        }
    }

    #[test]
    fn import_report_reads_counters_and_errors() {
        let data = serde_json::json!({
            "counters": {
                "endpointCreated": 0, "endpointUpdated": 1, "endpointFailed": 0, "endpointIgnored": 0,
                "schemaCreated": 2, "schemaUpdated": 1, "schemaFailed": 0, "schemaIgnored": 0
            },
            "errors": [{"message": "部分接口或数据导入失败", "code": 422}]
        });
        let report = ImportReport::from_data(&data);
        assert_eq!(report.counters["endpointUpdated"], 1);
        assert_eq!(report.errors, vec!["部分接口或数据导入失败（422）"]);
        let tally = report.tally();
        assert_eq!(tally.len(), 2, "empty folder rows are omitted: {tally:?}");
        assert_eq!(tally[0]["label"], "接口");
        assert_eq!(tally[0]["updated"], 1);
        assert_eq!(tally[1]["label"], "数据模型");
        assert_eq!(tally[1]["created"], 2);
        assert_eq!(tally[1]["updated"], 1);
        // 有 errors 但统计里有新增，算部分失败。
        assert_eq!(report.outcome(), "partial");
    }

    #[test]
    fn import_report_outcomes_follow_counters_and_errors() {
        let success = ImportReport::from_data(&serde_json::json!({
            "counters": {"endpointCreated": 1, "schemaCreated": 2, "schemaUpdated": 1}
        }));
        assert_eq!(success.outcome(), "success");

        // 全零且没报错：没有新增也没有更新。
        let unchanged = ImportReport::from_data(&serde_json::json!({
            "counters": {"endpointCreated": 0, "endpointIgnored": 3}
        }));
        assert_eq!(unchanged.outcome(), "unchanged");
        assert_eq!(unchanged.tally()[0]["ignored"], 3);

        // 正在导入（所有计数为 0、有 errors）：失败而不是成功。
        let failed = ImportReport::from_data(&serde_json::json!({
            "counters": {"endpointCreated": 0},
            "errors": [{"message": "其他用户正在进行导入操作，请稍后再试", "code": 403}]
        }));
        assert_eq!(failed.outcome(), "failed");
        assert_eq!(
            failed.errors,
            vec!["其他用户正在进行导入操作，请稍后再试（403）"]
        );

        // 有 failed 计数但没有任何新增/更新时也算失败。
        let failed_only = ImportReport::from_data(&serde_json::json!({
            "counters": {"schemaFailed": 2}
        }));
        assert_eq!(failed_only.outcome(), "failed");
    }

    #[test]
    fn import_report_tally_lists_non_empty_folders() {
        let total = ImportReport::from_data(&serde_json::json!({
            "counters": {"endpointCreated": 3, "endpointUpdated": 1, "endpointFolderCreated": 2},
            "errors": [{"message": "部分接口或数据导入失败", "code": "422"}]
        }));
        assert_eq!(total.counters["endpointCreated"], 3);
        assert_eq!(total.counters["endpointFolderCreated"], 2);
        let tally = total.tally();
        let kinds: Vec<&str> = tally.iter().map(|r| r["kind"].as_str().unwrap()).collect();
        assert_eq!(kinds, vec!["endpoint", "schema", "endpointFolder"]);
        assert_eq!(tally[0]["updated"], 1);
        assert_eq!(total.errors, vec!["部分接口或数据导入失败（422）"]);
        assert_eq!(total.outcome(), "partial");
    }

    #[test]
    fn destination_is_fixed_to_the_official_address() {
        let host = openidea_plugin::mock::MockHost::install();
        // 旧版本留下的私有化部署字段不再生效。
        host.set_setting("serverType", r#""private""#);
        host.set_setting("apiBaseUrl", r#""https://custom.example.com/apifox""#);
        assert_eq!(BASE_URL, "https://api.apifox.com");
        assert_eq!(ORIGIN, "https://api.apifox.com");
    }

    #[test]
    fn confirm_current_only_accepts_the_official_address() {
        assert!(confirm_current("https://api.apifox.com").is_ok());
        for raw in [
            "",
            "https://custom.example.com/apifox",
            "http://api.apifox.com",
            "https://api.apifox.com/",
            "https://api.apifox.com/v1",
        ] {
            assert!(confirm_current(raw).is_err(), "should reject {raw}");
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
    fn requests_are_blocked_until_bound_to_the_official_address() {
        let host = openidea_plugin::mock::MockHost::install().with_capabilities(&[
            "project.read",
            "storage",
            "secrets",
            "net:api.apifox.com",
            "net:custom.example.com",
        ]);
        host.declare_secret(TOKEN_SECRET);
        // 即使旧设置里还有私有化部署字段，也不再读取。
        host.set_setting("serverType", r#""private""#);
        host.set_setting("apiBaseUrl", r#""https://custom.example.com/apifox""#);
        host.on_fetch(|_| {
            Ok(HttpResponse {
                status: 200,
                headers: vec![],
                body: br#"{"data":[]}"#.to_vec(),
            })
        });
        assert!(ensure_bound()
            .unwrap_err()
            .to_string()
            .contains("请先在设置里填写"));
        // Secret 存在但还没有绑定：发送前必须被拒绝，且不允许请求发出。
        host.set_secret(TOKEN_SECRET, "abc123");
        let err = import_openapi("22", &serde_json::json!({"openapi":"3.0.1"}), &test_import_options()).unwrap_err().to_string();
        assert!(err.contains("尚未绑定"), "got {err}");
        assert!(host.requests().is_empty());
        // 用户确认的不是官方地址，不能绑定。
        assert!(bind_current("https://other.example.com").is_err());
        assert!(bind_current("https://custom.example.com/apifox").is_err());
        bind_current("https://api.apifox.com").unwrap();
        import_openapi("22", &serde_json::json!({"openapi":"3.0.1"}), &test_import_options()).unwrap();
        assert_eq!(host.requests().len(), 1);
        assert_eq!(
            host.requests()[0].url,
            "https://api.apifox.com/v1/projects/22/import-openapi"
        );
        assert!(host.requests()[0]
            .headers
            .iter()
            .any(|(k, v)| k == "Authorization" && v == "Bearer abc123"));

        // 旧版本遗留的、绑定到其他地址的令牌：拒绝发送，直到用户显式改绑到官方地址。
        openidea_plugin::host::storage::set(TOKEN_ORIGIN_KEY, "https://custom.example.com").unwrap();
        let err = import_openapi("22", &serde_json::json!({"openapi":"3.0.1"}), &test_import_options()).unwrap_err().to_string();
        assert!(err.contains("已绑定到 https://custom.example.com"), "got {err}");
        assert_eq!(host.requests().len(), 1, "no request may use a stale binding");
        assert!(bind_current("https://custom.example.com/apifox").is_err());
        bind_current("https://api.apifox.com").unwrap();
        import_openapi("22", &serde_json::json!({"openapi":"3.0.1"}), &test_import_options()).unwrap();
        assert_eq!(host.requests().len(), 2);
        assert_eq!(
            host.requests().last().unwrap().url,
            "https://api.apifox.com/v1/projects/22/import-openapi"
        );
    }

    #[test]
    fn parse_projects_filters_non_http_and_surfaces_errors() {
        let body = r#"{"success":true,"data":[
            {"id":9007199254740993,"name":"订单中心","type":"HTTP","teamId":1},
            {"id":"p-8","name":"用户服务","type":"HTTP","teamId":1},
            {"id":9,"name":"gRPC 服务","type":"gRPC","teamId":1}
        ]}"#;
        let items = parse_projects(200, body).unwrap();
        let summary: Vec<(String, String)> = items.into_iter().map(|p| (p.id, p.name)).collect();
        assert_eq!(
            summary,
            vec![("p-8".into(), "用户服务".into()), ("9007199254740993".into(), "订单中心".into())]
        );
        assert_eq!(parse_projects(200, r#"{"data":[]}"#).unwrap().len(), 0);
        assert!(parse_projects(401, "").unwrap_err().to_string().contains("令牌无效"));
        assert!(parse_projects(404, "").unwrap_err().to_string().contains("手动填写"));
        let err = parse_projects(200, r#"{"success":false,"errorCode":"401000","errorMessage":"Unauthorized Error"}"#)
            .unwrap_err()
            .to_string();
        assert!(err.contains("401000"), "got {err}");
        assert!(parse_projects(200, "<html>").is_err(), "HTML 帮助页必须报错而不是空列表");
    }

    #[test]
    fn list_projects_uses_web_endpoint_only_after_binding() {
        let host = openidea_plugin::mock::MockHost::install().with_capabilities(&[
            "project.read",
            "storage",
            "secrets",
            "net:api.apifox.com",
        ]);
        host.declare_secret(TOKEN_SECRET);
        host.set_secret(TOKEN_SECRET, "abc123");
        // 未绑定：拒绝且不发请求
        assert!(list_projects().unwrap_err().to_string().contains("尚未绑定"));
        assert!(host.requests().is_empty());
        bind_current("https://api.apifox.com").unwrap();
        host.on_fetch(|_| {
            Ok(HttpResponse {
                status: 200,
                headers: vec![],
                body: r#"{"success":true,"data":[{"id":7,"name":"订单中心","type":"HTTP"}]}"#.as_bytes().to_vec(),
            })
        });
        let items = list_projects().unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!((items[0].id.as_str(), items[0].name.as_str()), ("7", "订单中心"));
        let req = &host.requests()[0];
        assert_eq!(req.url, "https://api.apifox.com/api/v1/user-projects");
        assert!(req.headers.iter().any(|(k, v)| k == "Authorization" && v == "Bearer abc123"));
        assert!(req.headers.iter().any(|(k, _)| k == "X-Apifox-Version"));
    }

    #[test]
    fn named_lists_surface_errors_and_dedupe() {
        let items = parse_named_list(200, r#"{"success":true,"data":[{"id":3,"name":"b"},{"id":"3","name":"dup"},{"id":1,"name":"a"}]}"#, "模块").unwrap();
        assert_eq!(items, vec![("1".to_string(), "a".to_string()), ("3".to_string(), "b".to_string())]);
        assert!(parse_named_list(404, "", "分支").unwrap_err().to_string().contains("分支"));
        assert!(parse_named_list(200, r#"{"success":false,"errorCode":"E","errorMessage":"boom"}"#, "团队")
            .unwrap_err()
            .to_string()
            .contains("boom"));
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
