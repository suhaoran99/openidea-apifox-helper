// SPDX-License-Identifier: MIT
//! Apifox Helper for OpenIDEA：参照 JetBrains 版 Apifox Helper 官方插件的能力。
//!
//! 弹窗里完成全部流程：填令牌（存 IDE secrets）→ 选 Apifox 项目 →
//! 扫描当前项目接口（复用 api-search 的 Spring/Kotlin/JAX-RS/OpenFeign
//! 扫描器，含 DTO 模型解析）→ 勾选接口 → 一键转 OpenAPI 3.0 推送到 Apifox。

mod apifox;
#[allow(dead_code)]
mod openapi;
#[allow(dead_code)]
mod scan;

use std::collections::HashSet;

use openidea_plugin::views::{View, ViewEvent, Viewport, Views};
use openidea_plugin::{Error, Invocation, Plugin, host, register_plugin};

use scan::ScanOutcome;

/// 弹窗 id，与 plugin.toml 的 `[[contributes.dialogs]]` 对应。
const DIALOG: &str = "helper";
/// Controller 文件上限，避免超大仓库一次扫描卡死。
const MAX_CONTROLLER_FILES: usize = 4_000;

#[derive(Default)]
struct ApifoxHelper;

impl ApifoxHelper {
    fn handle_dialog_message(&mut self, text: &str, ctx: &Invocation) -> Result<(), Error> {
        let request: serde_json::Value = serde_json::from_str(text)
            .map_err(|err| Error::Invalid(format!("弹窗消息格式错误：{err}")))?;
        let op = request.get("op").and_then(|v| v.as_str()).unwrap_or("");
        let result = match op {
            "state" => self.op_state(),
            "setToken" => self.op_set_token(&request),
            "bindToken" => self.op_bind_token(&request),
            "listProjects" => apifox::list_projects().map(|items| {
                serde_json::json!({
                    "type": "projects",
                    "items": items.iter()
                        .map(|(id, name)| serde_json::json!({"id": id, "name": name}))
                        .collect::<Vec<_>>(),
                })
            }),
            "scan" => self.op_scan(),
            "push" => self.op_push(&request, ctx),
            "open" => {
                return self.op_open(&request);
            }
            "openSettings" => {
                return self.op_open_settings();
            }
            other => Err(Error::NotFound(format!("op {other}"))),
        };
        let payload = match result {
            Ok(value) => value,
            Err(err) => serde_json::json!({ "type": "error", "message": err.to_string() }),
        };
        let _ = host::post_view_message(DIALOG, &payload.to_string());
        Ok(())
    }

    /// 弹窗初始状态：设置默认值 + 令牌是否已配置。
    fn op_state(&self) -> Result<serde_json::Value, Error> {
        let destination = apifox::base_destination();
        let (destination_url, destination_origin, destination_error) = match &destination {
            Ok(dest) => (dest.base_url.clone(), dest.origin.clone(), String::new()),
            Err(err) => (String::new(), String::new(), err.to_string()),
        };
        let project_id = host::setting_string("projectId").unwrap_or_default();
        let project_id_error = apifox::validate_project_id(&project_id)
            .err()
            .map(|err| err.to_string())
            .unwrap_or_default();
        Ok(serde_json::json!({
            "type": "state",
            "tokenSet": host::secret_is_set(apifox::TOKEN_SECRET),
            "destination": destination_url,
            "destinationOrigin": destination_origin,
            "destinationError": destination_error,
            "boundOrigin": apifox::bound_origin().unwrap_or_default(),
            "projectId": project_id.trim(),
            "projectIdError": project_id_error,
            "apiBaseUrl": host::setting_string("apiBaseUrl").unwrap_or_default(),
            "endpointOverwrite": host::setting_string("endpointOverwriteBehavior")
                .unwrap_or_else(|| "AUTO_MERGE".into()),
            "schemaOverwrite": host::setting_string("schemaOverwriteBehavior")
                .unwrap_or_else(|| "AUTO_MERGE".into()),
        }))
    }

    fn op_set_token(&self, request: &serde_json::Value) -> Result<serde_json::Value, Error> {
        let token = request
            .get("token")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .unwrap_or("");
        if token.is_empty() {
            return Err("令牌不能为空".into());
        }
        let expected = request
            .get("destination")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let destination = apifox::confirm_current(expected)?;
        host::secret_set(apifox::TOKEN_SECRET, token)?;
        // 保存令牌的同时显式绑定到界面确认过的 HTTPS origin。
        host::storage::set(apifox::TOKEN_ORIGIN_KEY, &destination.origin)?;
        self.op_state()
    }

    /// 换推送目标（例如项目覆盖了 apiBaseUrl）后，必须由用户在弹窗里明确重新绑定。
    fn op_bind_token(&self, request: &serde_json::Value) -> Result<serde_json::Value, Error> {
        let expected = request
            .get("destination")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        if expected.is_empty() {
            return Err("缺少要确认的推送目标".into());
        }
        apifox::bind_current(expected)?;
        self.op_state()
    }

    /// 扫描当前项目，返回列表行（带稳定 key，推送时按 key 过滤）。
    fn op_scan(&self) -> Result<serde_json::Value, Error> {
        let spec = scan_outcome()?;
        let items: Vec<serde_json::Value> = spec
            .apis
            .iter()
            .filter(|api| !api.ignored && !api.file.is_empty())
            .map(|api| {
                serde_json::json!({
                    "key": openapi::api_key(api),
                    "method": api.method,
                    "path": api.path,
                    "name": api.display_name(),
                    "controller": api.class_name,
                    "deprecated": api.deprecated,
                    "params": api.params.len(),
                    "file": api.file,
                    "line": api.line,
                })
            })
            .collect();
        Ok(serde_json::json!({
            "type": "scan",
            "items": items,
            "files": spec.files,
            "limitHit": spec.limit_hit,
            "jarClasses": spec.jar_classes,
            "scope": host::storage::get("scanFile")
                .ok()
                .flatten()
                .filter(|s| !s.is_empty())
                .map(|s| s.rsplit('/').next().unwrap_or(&s).to_string())
                .unwrap_or_default(),
            "debug": host::storage::get("scopeDebug").ok().flatten().unwrap_or_default(),
        }))
    }

    /// 选中的接口转 OpenAPI 后推到 Apifox；必须使用弹窗已确认且仍与设置一致的项目 ID。
    fn op_push(&self, request: &serde_json::Value, _ctx: &Invocation) -> Result<serde_json::Value, Error> {
        let selected: HashSet<String> = request
            .get("keys")
            .and_then(|v| v.as_array())
            .map(|keys| {
                keys.iter()
                    .filter_map(|k| k.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        if selected.is_empty() {
            return Err("请先勾选要推送的接口".into());
        }
        let confirmed_project = apifox::validate_project_id(
            request
                .get("projectId")
                .and_then(|v| v.as_str())
                .unwrap_or(""),
        )?;
        let current_project = apifox::validate_project_id(
            &host::setting_string("projectId").unwrap_or_default(),
        )?;
        if confirmed_project != current_project {
            return Err(format!(
                "Apifox 项目 ID 已变为 {current_project}，与界面确认的 {confirmed_project} 不一致；请核对弹窗后重试。"
            )
            .into());
        }
        let confirmed = request
            .get("destination")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let destination = apifox::confirm_current(confirmed)?;
        apifox::ensure_bound(&destination)?;
        let spec = scan_outcome()?;
        let doc = openapi::build(&spec, Some(&selected));
        let opts = apifox::ImportOptions {
            endpoint_overwrite: host::setting_string("endpointOverwriteBehavior")
                .unwrap_or_else(|| "AUTO_MERGE".into()),
            schema_overwrite: host::setting_string("schemaOverwriteBehavior")
                .unwrap_or_else(|| "AUTO_MERGE".into()),
        };
        let counters = apifox::import_openapi(&current_project, &doc, &opts)?;
        Ok(serde_json::json!({ "type": "pushResult", "counters": counters }))
    }

    fn op_open(&self, request: &serde_json::Value) -> Result<(), Error> {
        let file = request
            .get("file")
            .and_then(|v| v.as_str())
            .ok_or("缺少源码路径")?;
        let line = request.get("line").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
        let column = request.get("column").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
        host::open_location(file, line, column)
    }

    /// 打开本插件的设置页（弹窗网页自己没有 IDE API，得靠插件侧代开）。
    fn op_open_settings(&self) -> Result<(), Error> {
        if host::open_settings(Some("suhaoran.apifox-helper")).is_err() {
            host::open_settings(None)?;
        }
        Ok(())
    }
}

/// 扫描入口：打开弹窗时抓到的文件优先只扫那一个文件，否则退回全项目。
fn scan_outcome() -> Result<ScanOutcome, Error> {
    let mut projects = host::projects()?;
    if projects.is_empty() {
        return Err("请先打开一个项目".into());
    }
    let project = projects.remove(0);
    // 打开弹窗时那个文件（Apifox Helper 官方行为：同步当前文件）。作用域存 storage，
    // wasm 每次调用可能是新实例，内存态不可靠。
    let file = host::storage::get("scanFile")
        .ok()
        .flatten()
        .unwrap_or_default();
    // Java/Kotlin 源码只扫这一个文件：省掉全项目 Controller 检索，
    // 路径常量与 DTO 仍按需反查，接口树与全量扫描一致。
    if file.ends_with(".java") || file.ends_with(".kt") {
        return scan::scan_file(&project, &file);
    }
    // 没抓到文件，或右键的不是源码文件时，退回全项目扫描。
    scan::scan_project(&project, MAX_CONTROLLER_FILES)
}

/// 抓当前编辑器文件所在模块前缀并持久化。run_command 时编辑器上下文还在；
/// 弹窗消息回调里没有，所以必须在打开弹窗那一下先记下来。
fn capture_scope(ctx: &Invocation) {
    let editor = ctx.editor();
    // 原始路径留一份排查用（弹窗底部能看到到底抓到了什么）。
    let raw = editor.as_ref().map(|e| e.path()).unwrap_or_default();
    let _ = host::storage::set("scopeDebug", &raw);
    let _ = host::storage::set("scanFile", &raw);
}

impl Plugin for ApifoxHelper {
    fn run_command(
        &mut self,
        id: &str,
        ctx: &Invocation,
        _arg: Option<&str>,
    ) -> Result<Option<String>, Error> {
        match id {
            "sync" => {
                capture_scope(ctx);
                host::reveal_view(DIALOG)?;
                Ok(None)
            }
            _ => Err(Error::NotFound(format!("command {id}"))),
        }
    }
}

impl Views for ApifoxHelper {
    fn render(
        &mut self,
        view: &str,
        _viewport: Option<Viewport>,
        ctx: &Invocation,
    ) -> Result<View, Error> {
        if view == DIALOG {
            // run_command 已抓过就别覆盖：render/消息回调的 invocation 往往没有编辑器上下文。
            let has_scope = matches!(host::storage::get("scanFile"), Ok(Some(v)) if !v.is_empty());
            if !has_scope {
                capture_scope(ctx);
            }
            return Ok(View::message(""));
        }
        Err(Error::NotFound(format!("view {view}")))
    }

    fn handle(&mut self, view: &str, event: ViewEvent, ctx: &Invocation) -> Result<(), Error> {
        if view != DIALOG {
            return Err(Error::NotFound(format!("view {view}")));
        }
        match event {
            ViewEvent::Message(text) => self.handle_dialog_message(&text, ctx),
            // 弹窗关闭 / 其他原生事件无需处理。
            _ => Ok(()),
        }
    }
}

register_plugin!(ApifoxHelper, views);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_reports_token_and_defaults() {
        let host = openidea_plugin::mock::MockHost::install();
        host.set_setting("endpointOverwriteBehavior", r#""KEEP_EXISTING""#);
        let mut plugin = ApifoxHelper::default();
        let ctx = host.invocation();
        plugin
            .handle_dialog_message(r#"{"op":"state"}"#, &ctx)
            .expect("state");
        let (_, text) = &host.view_messages()[0];
        let payload: serde_json::Value = serde_json::from_str(text).unwrap();
        assert_eq!(payload["type"], "state");
        assert_eq!(payload["tokenSet"], false);
        assert_eq!(payload["destination"], "https://api.apifox.com");
        assert_eq!(payload["boundOrigin"], "");
        assert_eq!(payload["destinationError"], "");
        assert_eq!(payload["endpointOverwrite"], "KEEP_EXISTING");
        assert_eq!(payload["schemaOverwrite"], "AUTO_MERGE");
    }

    #[test]
    fn state_reports_invalid_destination() {
        let host = openidea_plugin::mock::MockHost::install();
        host.set_setting("apiBaseUrl", r#""http://example.com""#);
        let mut plugin = ApifoxHelper::default();
        let ctx = host.invocation();
        plugin
            .handle_dialog_message(r#"{"op":"state"}"#, &ctx)
            .expect("state");
        let (_, text) = &host.view_messages()[0];
        let payload: serde_json::Value = serde_json::from_str(text).unwrap();
        assert_eq!(payload["destination"], "");
        assert_eq!(payload["destinationOrigin"], "");
        assert!(payload["destinationError"]
            .as_str()
            .unwrap()
            .contains("只允许 HTTPS"));
    }

    #[test]
    fn bind_token_message_requires_current_destination_and_secret() {
        let host = openidea_plugin::mock::MockHost::install();
        host.declare_secret(apifox::TOKEN_SECRET);
        host.set_secret(apifox::TOKEN_SECRET, "abc123");
        let mut plugin = ApifoxHelper::default();
        let ctx = host.invocation();
        plugin
            .handle_dialog_message(
                r#"{"op":"bindToken","destination":"https://other.example.com"}"#,
                &ctx,
            )
            .expect("bindToken handled");
        let (_, text) = &host.view_messages()[0];
        assert!(text.contains("推送目标已变"), "got {text}");
        plugin
            .handle_dialog_message(
                r#"{"op":"bindToken","destination":"https://api.apifox.com"}"#,
                &ctx,
            )
            .expect("bindToken handled");
        let (_, text) = &host.view_messages()[1];
        let payload: serde_json::Value = serde_json::from_str(text).unwrap();
        assert_eq!(payload["type"], "state");
        assert_eq!(payload["boundOrigin"], "https://api.apifox.com");
    }

    #[test]
    fn set_token_persists_into_secret() {
        let host = openidea_plugin::mock::MockHost::install();
        // mock 没有 manifest，需要手动声明插件可存的 secret。
        host.declare_secret(apifox::TOKEN_SECRET);
        let mut plugin = ApifoxHelper::default();
        let ctx = host.invocation();
        plugin
            .handle_dialog_message(
                r#"{"op":"setToken","token":" abc123 ","destination":"https://api.apifox.com"}"#,
                &ctx,
            )
            .expect("setToken");
        let (_, text) = &host.view_messages()[0];
        let payload: serde_json::Value = serde_json::from_str(text).unwrap();
        assert_eq!(payload["type"], "state");
        assert_eq!(payload["tokenSet"], true);
        assert_eq!(payload["boundOrigin"], "https://api.apifox.com");
        assert!(openidea_plugin::host::secret_is_set(apifox::TOKEN_SECRET));
    }

    #[test]
    fn set_token_requires_confirmed_destination() {
        let host = openidea_plugin::mock::MockHost::install();
        host.declare_secret(apifox::TOKEN_SECRET);
        let mut plugin = ApifoxHelper::default();
        let ctx = host.invocation();
        plugin
            .handle_dialog_message(r#"{"op":"setToken","token":"abc123"}"#, &ctx)
            .expect("setToken message handled");
        let (_, text) = &host.view_messages()[0];
        assert!(text.contains("推送目标已变"), "got {text}");
        assert!(!openidea_plugin::host::secret_is_set(apifox::TOKEN_SECRET));
    }

    #[test]
    fn set_token_rejects_empty() {
        let host = openidea_plugin::mock::MockHost::install();
        let mut plugin = ApifoxHelper::default();
        let ctx = host.invocation();
        plugin
            .handle_dialog_message(r#"{"op":"setToken","token":"  "}"#, &ctx)
            .expect("setToken message handled");
        let (_, text) = &host.view_messages()[0];
        assert!(text.contains("令牌不能为空"), "got {text}");
    }

    #[test]
    fn push_without_selection_reports_error() {
        let host = openidea_plugin::mock::MockHost::install();
        let mut plugin = ApifoxHelper::default();
        let ctx = host.invocation();
        plugin
            .handle_dialog_message(r#"{"op":"push","projectId":"1","keys":[]}"#, &ctx)
            .expect("push");
        let (_, text) = &host.view_messages()[0];
        assert!(text.contains("请先勾选"), "got {text}");
    }

    #[test]
    fn push_without_project_scans_and_builds_openapi() {
        let host = openidea_plugin::mock::MockHost::install();
        host.set_setting("projectId", "");
        host.add_file(
            "src/UserController.java",
            r#"
package com.acme;
@RestController
@RequestMapping("/api/user")
public class UserController {
    /** 查询用户详情 */
    @GetMapping("/{id}")
    public String get(@PathVariable Long id) { return ""; }
}
"#,
        );
        let mut plugin = ApifoxHelper::default();
        let ctx = host.invocation();
        // 先扫描拿 key。
        plugin
            .handle_dialog_message(r#"{"op":"scan"}"#, &ctx)
            .expect("scan");
        let (_, scan_text) = &host.view_messages()[0];
        let scan: serde_json::Value = serde_json::from_str(scan_text).unwrap();
        assert_eq!(scan["type"], "scan");
        let key = scan["items"][0]["key"].as_str().expect("key").to_string();

        // 空 projectId：推送应该在网络调用前失败并提示选项目。
        plugin
            .handle_dialog_message(
                &serde_json::json!({"op":"push","projectId":"","keys":[key]}).to_string(),
                &ctx,
            )
            .expect("push");
        let (_, push_text) = &host.view_messages()[1];
        assert!(push_text.contains("请先选择 Apifox 项目"), "got {push_text}");
    }

    #[test]
    fn push_requires_confirmed_destination_and_token_binding() {
        let host = openidea_plugin::mock::MockHost::install();
        host.declare_secret(apifox::TOKEN_SECRET);
        host.set_setting("projectId", r#""1""#);
        let mut plugin = ApifoxHelper::default();
        let ctx = host.invocation();
        // 没有用户在界面确认的目标，push 不得扫描/发送。
        plugin
            .handle_dialog_message(
                &serde_json::json!({"op":"push","projectId":"1","keys":["k1"]}).to_string(),
                &ctx,
            )
            .expect("push handled");
        let (_, text) = &host.view_messages()[0];
        assert!(text.contains("推送目标已变"), "got {text}");
        assert!(host.requests().is_empty());
        // 令牌未绑定目标，即使带了目标也必须拒绝。
        host.set_secret(apifox::TOKEN_SECRET, "abc123");
        plugin
            .handle_dialog_message(
                &serde_json::json!({
                    "op":"push", "projectId":"1", "keys":["k1"],
                    "destination":"https://api.apifox.com"
                })
                .to_string(),
                &ctx,
            )
            .expect("push handled");
        let (_, text) = &host.view_messages()[1];
        assert!(text.contains("尚未绑定"), "got {text}");
        assert!(host.requests().is_empty());
    }

    #[test]
    fn state_reports_project_id_validation() {
        let host = openidea_plugin::mock::MockHost::install();
        host.set_setting("projectId", r#"" 12/34 ""#);
        let mut plugin = ApifoxHelper::default();
        let ctx = host.invocation();
        plugin
            .handle_dialog_message(r#"{"op":"state"}"#, &ctx)
            .expect("state");
        let (_, text) = &host.view_messages()[0];
        let payload: serde_json::Value = serde_json::from_str(text).unwrap();
        assert_eq!(payload["projectId"], "12/34");
        assert!(payload["projectIdError"]
            .as_str()
            .unwrap()
            .contains("单个路径段"));

        host.set_setting("projectId", r#"" 123 ""#);
        plugin
            .handle_dialog_message(r#"{"op":"state"}"#, &ctx)
            .expect("state");
        let (_, text) = &host.view_messages()[1];
        let payload: serde_json::Value = serde_json::from_str(text).unwrap();
        assert_eq!(payload["projectId"], "123");
        assert_eq!(payload["projectIdError"], "");
    }

    #[test]
    fn push_requires_confirmed_project_id_and_checks_current_setting() {
        let host = openidea_plugin::mock::MockHost::install().with_capabilities(&[
            "project.read",
            "storage",
            "secrets",
            "net:api.apifox.com",
        ]);
        host.declare_secret(apifox::TOKEN_SECRET);
        host.set_secret(apifox::TOKEN_SECRET, "abc123");
        host.set_setting("projectId", r#""22""#);
        host.set_setting("apiBaseUrl", r#""https://api.apifox.com""#);
        apifox::bind_current("https://api.apifox.com").unwrap();
        let mut plugin = ApifoxHelper::default();
        let ctx = host.invocation();

        let messages = [
            r#"{"op":"push","keys":["k1"],"destination":"https://api.apifox.com"}"#,
            r#"{"op":"push","keys":["k1"],"projectId":"11","destination":"https://api.apifox.com"}"#,
            r#"{"op":"push","keys":["k1"],"projectId":"../22","destination":"https://api.apifox.com"}"#,
        ];
        for (index, message) in messages.iter().enumerate() {
            plugin
                .handle_dialog_message(message, &ctx)
                .expect("push handled");
            let (_, text) = &host.view_messages()[index];
            let expected = ["请先选择 Apifox 项目", "项目 ID 已变为 22", "项目 ID 无效"][index];
            assert!(text.contains(expected), "got {text}");
        }
        assert!(host.requests().is_empty());
    }

    #[test]
    fn push_uses_the_confirmed_current_project_id() {
        let host = openidea_plugin::mock::MockHost::install().with_capabilities(&[
            "project.read",
            "storage",
            "secrets",
            "net:api.apifox.com",
        ]);
        host.declare_secret(apifox::TOKEN_SECRET);
        host.set_secret(apifox::TOKEN_SECRET, "abc123");
        host.set_setting("projectId", r#""42""#);
        host.set_setting("apiBaseUrl", r#""https://api.apifox.com""#);
        apifox::bind_current("https://api.apifox.com").unwrap();
        host.add_file(
            "src/UserController.java",
            r#"
package com.acme;
@RestController
@RequestMapping("/api/user")
public class UserController {
    /** 查询用户详情 */
    @GetMapping("/{id}")
    public String get(@PathVariable Long id) { return ""; }
}
"#,
        );
        host.on_fetch(|_| {
            Ok(openidea_plugin::HttpResponse {
                status: 200,
                headers: vec![],
                body: br#"{"data":{"createdEndpoints":1}}"#.to_vec(),
            })
        });
        let mut plugin = ApifoxHelper::default();
        let ctx = host.invocation();
        plugin
            .handle_dialog_message(r#"{"op":"scan"}"#, &ctx)
            .expect("scan");
        let (_, scan_text) = &host.view_messages()[0];
        let scan: serde_json::Value = serde_json::from_str(scan_text).unwrap();
        let key = scan["items"][0]["key"].as_str().expect("key").to_string();

        plugin
            .handle_dialog_message(
                &serde_json::json!({
                    "op":"push", "projectId":"42", "keys":[key],
                    "destination":"https://api.apifox.com"
                })
                .to_string(),
                &ctx,
            )
            .expect("push handled");
        let (_, text) = &host.view_messages()[1];
        let payload: serde_json::Value = serde_json::from_str(text).unwrap();
        assert_eq!(payload["type"], "pushResult", "got {text}");
        assert_eq!(host.requests().len(), 1);
        assert_eq!(
            host.requests()[0].url,
            "https://api.apifox.com/v1/projects/42/import-openapi"
        );
    }
}
