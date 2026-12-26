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
use openidea_plugin::{
    Error, Invocation, Plugin, Project, host, register_plugin,
};

use scan::ScanOutcome;

/// 弹窗 id，与 plugin.toml 的 `[[contributes.dialogs]]` 对应。
const DIALOG: &str = "helper";
/// 独立的「选择 Apifox 项目」弹窗 id（命令「Apifox Helper: 选择 Apifox 项目」打开）。
const PROJECT_DIALOG: &str = "project";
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
            "state" => self.op_state(ctx),
            "setToken" => self.op_set_token(&request, ctx),
            "bindToken" => self.op_bind_token(&request, ctx),
            "selectProject" => self.op_select_project(&request, ctx),
            "listProjects" => list_projects_payload(),
            "listTeams" => list_teams_payload(),
            "scan" => self.op_scan(ctx),
            "push" => self.op_push(&request, ctx),
            "open" => {
                return self.op_open(&request);
            }
            "openSettings" => {
                return self.op_open_settings(&request);
            }
            other => Err(Error::NotFound(format!("op {other}"))),
        };
        let payload = match result {
            Ok(value) => value,
            Err(err) => serde_json::json!({ "type": "error", "op": op, "message": err.to_string() }),
        };
        let _ = host::post_view_message(DIALOG, &payload.to_string());
        Ok(())
    }

    /// 项目选择弹窗的消息：显示当前已选项目、拉取团队/项目列表、选择或清除。
    /// 宿主的设置页是静态 schema，插件写不进动态文字；当前选择在这个弹窗顶部常显。
    fn handle_project_message(&mut self, text: &str, ctx: &Invocation) -> Result<(), Error> {
        let request: serde_json::Value = serde_json::from_str(text)
            .map_err(|err| Error::Invalid(format!("弹窗消息格式错误：{err}")))?;
        let op = request.get("op").and_then(|v| v.as_str()).unwrap_or("");
        let result = match op {
            "state" => self.op_state(ctx),
            "selectProject" => self.op_select_project(&request, ctx),
            "listProjects" => list_projects_payload(),
            "listTeams" => list_teams_payload(),
            other => Err(Error::NotFound(format!("op {other}"))),
        };
        let payload = match result {
            Ok(value) => value,
            Err(err) => serde_json::json!({ "type": "error", "op": op, "message": err.to_string() }),
        };
        let _ = host::post_view_message(PROJECT_DIALOG, &payload.to_string());
        Ok(())
    }

    /// 弹窗初始状态：设置默认值 + 令牌是否已配置。
    fn op_state(&self, ctx: &Invocation) -> Result<serde_json::Value, Error> {
        let (project_id, project_name, project_source) = selected_project(ctx);
        // 还没选项目不算错误：只校验非空 ID，避免盖掉真正的令牌/绑定提示。
        let project_id_error = if project_id.is_empty() {
            String::new()
        } else {
            apifox::validate_project_id(&project_id)
                .err()
                .map(|err| err.to_string())
                .unwrap_or_default()
        };
        Ok(serde_json::json!({
            "type": "state",
            "tokenSet": host::secret_is_set(apifox::TOKEN_SECRET),
            "destination": apifox::BASE_URL,
            "destinationOrigin": apifox::ORIGIN,
            "destinationError": "",
            "boundOrigin": apifox::bound_origin().unwrap_or_default(),
            "projectId": project_id,
            "projectName": project_name,
            "projectIdSource": project_source,
            "projectIdError": project_id_error,
            "endpointOverwrite": host::setting_string("endpointOverwriteBehavior")
                .unwrap_or_else(|| "AUTO_MERGE".into()),
            "schemaOverwrite": host::setting_string("schemaOverwriteBehavior")
                .unwrap_or_else(|| "AUTO_MERGE".into()),
        }))
    }

    /// 弹窗里选择/填写的项目（按 IDE 项目根存 storage）；清空即清除当前 IDE 项目的选择。
    fn op_select_project(
        &self,
        request: &serde_json::Value,
        ctx: &Invocation,
    ) -> Result<serde_json::Value, Error> {
        let id = request
            .get("id")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .unwrap_or("");
        let name = request
            .get("name")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .unwrap_or("");
        if id.is_empty() {
            clear_selected_project(ctx)?;
            return self.op_state(ctx);
        }
        let id = apifox::validate_project_id(id)?;
        store_selected_project(ctx, &id, name)?;
        self.op_state(ctx)
    }

    fn op_set_token(
        &self,
        request: &serde_json::Value,
        ctx: &Invocation,
    ) -> Result<serde_json::Value, Error> {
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
        apifox::confirm_current(expected)?;
        host::secret_set(apifox::TOKEN_SECRET, token)?;
        // 保存令牌的同时显式绑定到界面确认过的 HTTPS origin。
        host::storage::set(apifox::TOKEN_ORIGIN_KEY, apifox::ORIGIN)?;
        self.op_state(ctx)
    }

    /// 用户要求把令牌重新绑定到官方推送地址。
    fn op_bind_token(
        &self,
        request: &serde_json::Value,
        ctx: &Invocation,
    ) -> Result<serde_json::Value, Error> {
        let expected = request
            .get("destination")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        if expected.is_empty() {
            return Err("缺少要确认的推送目标".into());
        }
        apifox::bind_current(expected)?;
        self.op_state(ctx)
    }

    /// 扫描当前项目，返回列表行（带稳定 key，推送时按 key 过滤）。
    fn op_scan(&self, ctx: &Invocation) -> Result<serde_json::Value, Error> {
        let (_, spec) = scan_outcome(ctx)?;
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
    fn op_push(&self, request: &serde_json::Value, ctx: &Invocation) -> Result<serde_json::Value, Error> {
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
        // 必须与当前 IDE 项目名下选中的 Apifox 项目一致（别的项目选的不算）。
        let confirmed_project = request
            .get("projectId")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .unwrap_or("")
            .to_string();
        let confirmed_project = apifox::validate_project_id(&confirmed_project)?;
        let (selected_id, selected_name, _) = selected_project(ctx);
        let default_project = apifox::validate_project_id(&selected_id)?;
        if confirmed_project != default_project {
            let detail = if selected_name.is_empty() {
                default_project.clone()
            } else {
                format!("{}（ID {default_project}）", selected_name)
            };
            return Err(format!(
                "Apifox 项目已变为 {detail}，与界面确认的 {confirmed_project} 不一致；请核对弹窗后重试。"
            )
            .into());
        }
        let confirmed = request
            .get("destination")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        apifox::confirm_current(confirmed)?;
        apifox::ensure_bound()?;
        let (_, spec) = scan_outcome(ctx)?;
        let selected_keys: HashSet<String> = spec
            .apis
            .iter()
            .map(openapi::api_key)
            .filter(|key| selected.contains(key))
            .collect();
        if selected_keys.is_empty() {
            return Err("勾选的接口不在本次扫描结果里，请重新扫描".into());
        }
        let doc = openapi::build(&spec, Some(&selected_keys));
        let opts = apifox::ImportOptions {
            endpoint_overwrite: host::setting_string("endpointOverwriteBehavior")
                .unwrap_or_else(|| "AUTO_MERGE".into()),
            schema_overwrite: host::setting_string("schemaOverwriteBehavior")
                .unwrap_or_else(|| "AUTO_MERGE".into()),
        };
        let one = apifox::import_openapi(&default_project, &doc, &opts)?;
        let report = apifox::ImportReport::from_data(&one);
        let label = if selected_name.is_empty() {
            default_project.clone()
        } else {
            selected_name.clone()
        };
        let pushed = serde_json::json!({
            "projectId": default_project,
            "label": label,
            "count": selected_keys.len(),
            "outcome": report.outcome(),
            "tally": report.tally(),
            "errors": report.errors,
        });
        Ok(serde_json::json!({
            "type": "pushResult",
            "outcome": report.outcome(),
            "tally": report.tally(),
            "errors": report.errors,
            "projects": [pushed],
        }))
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
    /// 设置放在插件的一级设置页（无 pages），直接打开插件设置节点。
    fn op_open_settings(&self, _request: &serde_json::Value) -> Result<(), Error> {
        host::open_settings(None)
    }
}

/// 选择器：当前令牌可见的 Apifox 项目（含团队 id 供分组）。
fn list_projects_payload() -> Result<serde_json::Value, Error> {
    apifox::list_projects().map(|items| {
        serde_json::json!({
            "type": "projects",
            "items": items.iter()
                .map(|p| serde_json::json!({"id": p.id, "name": p.name, "teamId": p.team_id}))
                .collect::<Vec<_>>(),
        })
    })
}

/// 选择器：当前令牌可见的 Apifox 团队。
fn list_teams_payload() -> Result<serde_json::Value, Error> {
    apifox::list_teams().map(|items| {
        serde_json::json!({
            "type": "teams",
            "items": items.iter()
                .map(|(id, name)| serde_json::json!({"id": id, "name": name}))
                .collect::<Vec<_>>(),
        })
    })
}

/// 扫描入口：打开弹窗时抓到的文件优先只扫那一个文件，否则退回全项目。
fn scan_outcome(ctx: &Invocation) -> Result<(Project, ScanOutcome), Error> {
    let project = current_project(ctx)?;
    let outcome = scan_project_of(&project)?;
    Ok((project, outcome))
}

/// 弹窗所在窗口的项目优先；没有窗口上下文（老版本 IDE）时退回第一个打开的项目。
/// 多窗口时 `host::projects()` 的第一个未必是当前窗口，读文件会落到别的项目根上。
fn current_project(ctx: &Invocation) -> Result<Project, Error> {
    if let Some(project) = ctx.project() {
        return Ok(project);
    }
    let mut projects = host::projects()?;
    if projects.is_empty() {
        return Err("请先打开一个项目".into());
    }
    Ok(projects.remove(0))
}

fn post_progress(message: &str) {
    let payload = serde_json::json!({ "type": "progress", "message": message });
    let _ = host::post_view_message(DIALOG, &payload.to_string());
}

fn scan_project_of(project: &Project) -> Result<ScanOutcome, Error> {
    let started = std::time::Instant::now();
    // 打开弹窗时那个文件（Apifox Helper 官方行为：同步当前文件）。作用域存 storage，
    // wasm 每次调用可能是新实例，内存态不可靠。
    let file = host::storage::get("scanFile")
        .ok()
        .flatten()
        .unwrap_or_default();
    if !file.is_empty() {
        post_progress(&format!("正在按当前文件扫描：{file}"));
    } else {
        post_progress("没有抓到编辑器文件，正在全项目扫描…");
    }
    // Java/Kotlin 源码只扫这一个文件：省掉全项目 Controller 检索，
    // 路径常量与 DTO 仍按需反查，接口树与全量扫描一致。
    if file.ends_with(".java") || file.ends_with(".kt") {
        let mut path = readable_variant(&project, &file);
        // 项目根与编辑器路径格式不一致时（远程项目 / 多根工作区），按文件名在
        // 项目里精准定位：glob 在宿主侧执行只返回路径，毫秒级，避免掉进全项目回扫。
        if project.read_file(&path).is_err() {
            if let Some(located) = locate_by_basename(&project, &file) {
                post_progress(&format!("编辑器路径读不到，按文件名定位到 {located}"));
                path = located;
            }
        }
        post_progress(&format!("正在解析当前文件 {path} …"));
        let outcome = scan::scan_file(&project, &path)?;
        if !outcome.apis.is_empty() {
            note_scope_debug_at(&project, &path, "单文件", outcome.apis.len(), Some(started));
            return Ok(outcome);
        }
        // 单文件没扫出接口：可能读文件失败（路径格式/远程项目），也可能真没有
        // 接口。退回全项目扫描再按这个文件过滤；过滤后仍为空才下结论。
        post_progress("单文件没扫出接口，正在全项目回扫（大项目可能要等一会）…");
        let mut full = scan::scan_project(&project, MAX_CONTROLLER_FILES)?;
        let keep: Vec<scan::Api> = full
            .apis
            .iter()
            .filter(|api| same_file(&api.file, &file))
            .cloned()
            .collect();
        if keep.is_empty() {
            // 全项目里也没有这个文件的接口：维持空结果，弹窗照常提示没扫到。
            note_scope_debug_at(&project, &path, "全项目回扫", 0, Some(started));
            return Ok(outcome);
        }
        full.apis = keep;
        note_scope_debug(&project, &path, "全项目回扫(命中)", full.apis.len());
        return Ok(full);
    }
    // 没抓到文件，或右键的不是源码文件时，退回全项目扫描。
    scan::scan_project(&project, MAX_CONTROLLER_FILES)
}

/// 调用方窗口所属 IDE 项目的根路径（去掉末尾斜杠，作为「按项目存」的 key）。
fn invocation_root(ctx: &Invocation) -> Option<String> {
    let root = ctx.project()?.root().ok()?;
    let trimmed = root.trim_end_matches(['/', '\\']);
    Some(if trimmed.is_empty() {
        root
    } else {
        trimmed.to_string()
    })
}

fn parse_selected_record(value: &serde_json::Value) -> Option<(String, String, &'static str)> {
    let id = value
        .get("id")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .unwrap_or("");
    if id.is_empty() {
        return None;
    }
    let name = value
        .get("name")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    Some((id.to_string(), name, "selected"))
}

fn read_selected_projects() -> serde_json::Map<String, serde_json::Value> {
    host::storage::get(apifox::PROJECTS_BY_ROOT_KEY)
        .ok()
        .flatten()
        .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok())
        .and_then(|value| value.as_object().cloned())
        .unwrap_or_default()
}

fn write_selected_projects(
    by_root: &serde_json::Map<String, serde_json::Value>,
) -> Result<(), Error> {
    host::storage::set(
        apifox::PROJECTS_BY_ROOT_KEY,
        &serde_json::Value::Object(by_root.clone()).to_string(),
    )
}

/// 当前生效的 Apifox 项目：只看当前 IDE 项目在 storage 里选过的
/// （「选择项目…」/弹窗写入），别的项目的选择互不影响。
/// 返回 (id, name, source)，选过时 source 为 "selected"，否则为 ""。
fn selected_project(ctx: &Invocation) -> (String, String, &'static str) {
    let Some(root) = invocation_root(ctx) else {
        return (String::new(), String::new(), "");
    };
    let mut by_root = read_selected_projects();
    if let Some(value) = by_root.get(&root) {
        return parse_selected_record(value).unwrap_or_default();
    }
    // 旧版只有一份全局选择：升级后第一次读到就搬进当前 IDE 项目并删掉全局
    // key，之后别的项目不会再看到它。
    let legacy = host::storage::get(apifox::LEGACY_PROJECT_KEY)
        .ok()
        .flatten()
        .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok())
        .and_then(|value| parse_selected_record(&value));
    if let Some(record) = legacy {
        by_root.insert(
            root,
            serde_json::json!({ "id": record.0, "name": record.1 }),
        );
        if write_selected_projects(&by_root).is_ok() {
            let _ = host::storage::delete(apifox::LEGACY_PROJECT_KEY);
        }
        return record;
    }
    (String::new(), String::new(), "")
}

/// 把选中的 Apifox 项目记到「当前 IDE 项目根」名下。
fn store_selected_project(ctx: &Invocation, id: &str, name: &str) -> Result<(), Error> {
    let Some(root) = invocation_root(ctx) else {
        return Err("当前窗口没有打开 IDE 项目，无法保存 Apifox 项目选择".into());
    };
    let mut by_root = read_selected_projects();
    by_root.insert(root, serde_json::json!({ "id": id, "name": name }));
    write_selected_projects(&by_root)
}

/// 只清掉当前 IDE 项目的选择，别的项目不受影响。
fn clear_selected_project(ctx: &Invocation) -> Result<(), Error> {
    let Some(root) = invocation_root(ctx) else {
        return Ok(());
    };
    let mut by_root = read_selected_projects();
    if by_root.remove(&root).is_some() {
        write_selected_projects(&by_root)?;
    }
    Ok(())
}

/// 读不到就换路径形态再试：编辑器给绝对路径，项目接口绝对/相对都收，
/// 但远程项目等场景下两边格式可能对不上。
fn readable_variant(project: &Project, file: &str) -> String {
    if project.read_file(file).is_ok() {
        return file.to_string();
    }
    if let Ok(root) = project.root() {
        let root = root.trim_end_matches('/');
        if let Some(rel) = file.strip_prefix(root) {
            let rel = rel.trim_start_matches('/');
            if project.read_file(rel).is_ok() {
                return rel.to_string();
            }
        } else {
            let abs = format!("{root}/{file}");
            if project.read_file(&abs).is_ok() {
                return abs;
            }
        }
    }
    file.to_string()
}

/// 编辑器路径读不到时按文件名定位项目内同名文件。同名文件可能分布在多个模块，
/// 取与编辑器路径后缀最接近的那个；定位到的文件必须可读，否则返回 None。
fn locate_by_basename(project: &Project, file: &str) -> Option<String> {
    let name = file.rsplit(['/', '\\']).next()?;
    if name.is_empty() || !name.contains('.') {
        return None;
    }
    let found = project.find_files(&format!("**/{name}"), 200).ok()?;
    let mut best: Option<(usize, String)> = None;
    for candidate in found {
        if project.read_file(&candidate).is_err() {
            continue;
        }
        let score = common_suffix_segments(&candidate, file);
        if best.as_ref().map_or(true, |(s, _)| score > *s) {
            best = Some((score, candidate));
        }
    }
    best.map(|(_, path)| path)
}

/// 两个路径从末尾按段比较的最长公共段数，用于在同名文件间挑最像的。
fn common_suffix_segments(a: &str, b: &str) -> usize {
    let sa: Vec<_> = a.split('/').collect();
    let normalized = b.replace('\\', "/");
    let sb: Vec<_> = normalized.split('/').collect();
    sa.iter()
        .rev()
        .zip(sb.iter().rev())
        .take_while(|(x, y)| x == y)
        .count()
}

/// 编辑器路径与扫描结果里的文件路径对得上吗：绝对/相对形态互认（带斜杠边界），
/// 最后按文件名兜底。
fn same_file(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    let na = format!("/{}", a.trim_start_matches('/'));
    let nb = format!("/{}", b.trim_start_matches('/'));
    if na.ends_with(&nb) || nb.ends_with(&na) {
        return true;
    }
    let base_a = a.rsplit('/').next().unwrap_or(a);
    let base_b = b.rsplit('/').next().unwrap_or(b);
    base_a == base_b
}

/// 单文件扫描诊断写进 scopeDebug：弹窗底部能直接看到读没读成、走了哪条路、扫到几个。
fn note_scope_debug(project: &Project, path: &str, mode: &str, apis: usize) {
    note_scope_debug_at(project, path, mode, apis, None);
}

fn note_scope_debug_at(
    project: &Project,
    path: &str,
    mode: &str,
    apis: usize,
    started: Option<std::time::Instant>,
) {
    let read = match project.read_file(path) {
        Ok(_) => "ok".to_string(),
        Err(err) => format!("fail({err})"),
    };
    let root = project.root().unwrap_or_else(|_| "?".into());
    let elapsed = started
        .map(|t| format!(" 耗时={:.1}s", t.elapsed().as_secs_f32()))
        .unwrap_or_default();
    let _ = host::storage::set(
        "scopeDebug",
        &format!("根={root} | {path} | 读取={read} 模式={mode} 接口={apis}{elapsed}"),
    );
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
            // 命令「Apifox Helper: 选择 Apifox 项目」：打开独立项目弹窗（顶部始终显示当前已选项目，
            // 可更换，也可点 × 清除）。宿主的设置页本身是静态 schema，插件写不进动态文字。
            "pick-project" => {
                if invocation_root(ctx).is_none() {
                    return Err("✘ 选择项目失败：请先打开一个 IDE 项目".into());
                }
                // 用户在命令面板运行「选择 Apifox 项目」（或主弹窗点「更换」）即确认使用官方地址：令牌还没绑过时直接绑上。
                // 已绑到官方地址则不动；项目弹窗里才能拉取团队/项目列表。
                if host::secret_is_set(apifox::TOKEN_SECRET) && apifox::bound_origin().is_none() {
                    host::storage::set(apifox::TOKEN_ORIGIN_KEY, apifox::ORIGIN)?;
                }
                host::reveal_view(PROJECT_DIALOG)?;
                Ok(None)
            }
            // 命令结果的提示文字只能经宿主的错误提示显示（仅 Err 会被渲染，始终是红色）；
            // 成功也用 Err 带回，借 ✅/✘ 前缀区分成败。
            "test-token" => match apifox::test_token() {
                Ok((teams, projects)) => Err(format!(
                    "✅ 令牌可用：可见 {teams} 个团队、{projects} 个项目"
                )
                .into()),
                Err(err) => Err(format!("✘ 令牌测试失败：{err}").into()),
            },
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
        if view == PROJECT_DIALOG {
            return Ok(View::message(""));
        }
        Err(Error::NotFound(format!("view {view}")))
    }

    fn handle(&mut self, view: &str, event: ViewEvent, ctx: &Invocation) -> Result<(), Error> {
        if view == PROJECT_DIALOG {
            return match event {
                ViewEvent::Message(text) => self.handle_project_message(&text, ctx),
                _ => Ok(()),
            };
        }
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

    /// 在某个 IDE 项目根名下放一份 Apifox 项目选择（等同在项目弹窗 / 接口弹窗选过）。
    fn set_selected_project(root: &str, id: &str, name: &str) {
        let mut by_root = serde_json::Map::new();
        by_root.insert(root.to_string(), serde_json::json!({ "id": id, "name": name }));
        openidea_plugin::host::storage::set(
            apifox::PROJECTS_BY_ROOT_KEY,
            &serde_json::Value::Object(by_root).to_string(),
        )
        .unwrap();
    }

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
    fn state_has_no_project_error_before_selection() {
        let host = openidea_plugin::mock::MockHost::install();
        let mut plugin = ApifoxHelper::default();
        let ctx = host.invocation();
        plugin
            .handle_dialog_message(r#"{"op":"state"}"#, &ctx)
            .expect("state");
        let (_, text) = &host.view_messages()[0];
        let payload: serde_json::Value = serde_json::from_str(text).unwrap();
        assert_eq!(payload["projectId"], "");
        assert_eq!(payload["projectIdError"], "");
    }

    #[test]
    fn scan_locates_the_editor_file_by_basename_when_unreadable() {
        let host = openidea_plugin::mock::MockHost::install()
            .with_capabilities(&["project.read", "storage"]);
        host.set_project_root(Some("/project"));
        let controller = r#"
@RestController
@RequestMapping("/users")
class UserController {
    @GetMapping("/{id}") UserVO get(Long id) { return null; }
}
"#;
        host.add_file("/project/src/main/java/com/x/UserController.java", controller);
        // 编辑器路径带项目外前缀（远程项目常见），readable_variant 救不回来，
        // 应按文件名定位到项目内的同名文件并单文件扫描，而不是全项目回扫。
        host::storage::set("scanFile", "/Users/me/work/remote/com/x/UserController.java").unwrap();
        let mut plugin = ApifoxHelper::default();
        let ctx = host.invocation();
        plugin
            .handle_dialog_message(r#"{"op":"scan"}"#, &ctx)
            .expect("scan");
        let payload = view_json(&host, "scan");
        let debug = payload["debug"].as_str().unwrap();
        assert!(debug.contains("模式=单文件"), "got {debug}");
        assert!(debug.contains("读取=ok"), "got {debug}");
        assert!(payload["items"].as_array().unwrap().len() >= 1);
    }

    #[test]
    fn scan_single_file_scope_reports_direct_mode() {
        let host = openidea_plugin::mock::MockHost::install()
            .with_capabilities(&["project.read", "storage"]);
        host.set_project_root(Some("/project"));
        let controller = r#"
@RestController
@RequestMapping("/users")
class UserController {
    @GetMapping("/{id}") UserVO get(Long id) { return null; }
}
"#;
        host.add_file("/project/src/main/java/com/x/UserController.java", controller);
        host.open_editor(
            "/project/src/main/java/com/x/UserController.java",
            "java",
            controller,
            &[],
        );
        let mut plugin = ApifoxHelper::default();
        let ctx = host.invocation();
        plugin.render("helper", None, &ctx).expect("render captures scope");
        plugin
            .handle_dialog_message(r#"{"op":"scan"}"#, &ctx)
            .expect("scan");
        let payload = view_json(&host, "scan");
        assert_eq!(payload["type"], "scan");
        assert_eq!(payload["scope"], "UserController.java");
        let debug = payload["debug"].as_str().unwrap();
        assert!(debug.contains("模式=单文件"), "got {debug}");
        assert!(debug.contains("读取=ok"), "got {debug}");
        assert!(payload["items"].as_array().unwrap().len() >= 1);
    }


/// progress 进度消息会穿插在结果消息之间，测试按 type 找，不按下标。
fn view_json(host: &openidea_plugin::mock::MockHost, kind: &str) -> serde_json::Value {
    for (_, text) in host.view_messages() {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) {
            if v.get("type").and_then(|t| t.as_str()) == Some(kind) {
                return v;
            }
        }
    }
    panic!("no {kind} view message; got {:?}", host.view_messages());
}

    #[test]
    fn scan_file_without_apis_falls_back_to_full_scan() {
        let host = openidea_plugin::mock::MockHost::install()
            .with_capabilities(&["project.read", "storage"]);
        host.set_project_root(Some("/project"));
        // 当前文件没有任何接口注解。
        let plain = "class NotController {\n    void helper() {}\n}\n";
        host.open_editor("/project/src/main/java/com/x/NotController.java", "java", plain, &[]);
        // 项目里另有带接口的 Controller。
        let controller = r#"
@RestController
@RequestMapping("/orders")
class OrderController {
    @GetMapping("/all") Object all() { return null; }
}
"#;
        host.add_file("/project/src/main/java/com/y/OrderController.java", controller);
        let mut plugin = ApifoxHelper::default();
        let ctx = host.invocation();
        plugin.render("helper", None, &ctx).expect("render captures scope");
        plugin
            .handle_dialog_message(r#"{"op":"scan"}"#, &ctx)
            .expect("scan");
        let payload = view_json(&host, "scan");
        // 该文件确实没有接口：全项目回扫过滤后仍为空，结果保持空并给出诊断。
        assert_eq!(payload["items"].as_array().unwrap().len(), 0);
        let debug = payload["debug"].as_str().unwrap();
        assert!(debug.contains("全项目回扫"), "got {debug}");
    }

    #[test]
    fn state_always_reports_official_destination_and_ignores_legacy_private_settings() {
        let host = openidea_plugin::mock::MockHost::install();
        // 旧版本留下的私有化部署字段：不再读取，界面仍显示官方地址。
        host.set_setting("serverType", r#""private""#);
        host.set_setting("apiBaseUrl", r#""http://example.com""#);
        let mut plugin = ApifoxHelper::default();
        let ctx = host.invocation();
        plugin
            .handle_dialog_message(r#"{"op":"state"}"#, &ctx)
            .expect("state");
        let (_, text) = &host.view_messages()[0];
        let payload: serde_json::Value = serde_json::from_str(text).unwrap();
        assert_eq!(payload["destination"], "https://api.apifox.com");
        assert_eq!(payload["destinationOrigin"], "https://api.apifox.com");
        assert_eq!(payload["destinationError"], "");
        assert!(payload.get("apiBaseUrl").is_none(), "no private address in state");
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
        assert!(text.contains("推送地址应为"), "got {text}");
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
        assert!(text.contains("推送地址应为"), "got {text}");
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
    fn select_project_persists_and_state_reports_it() {
        let host = openidea_plugin::mock::MockHost::install();
        host.set_project_root(Some("/project"));
        let mut plugin = ApifoxHelper::default();
        let ctx = host.invocation();
        // 未选择项目时返回空目标（不再回退设置里的 projectId）。
        plugin
            .handle_dialog_message(r#"{"op":"state"}"#, &ctx)
            .expect("state");
        let (_, text) = &host.view_messages()[0];
        let payload: serde_json::Value = serde_json::from_str(text).unwrap();
        assert_eq!(payload["projectId"], "");
        assert_eq!(payload["projectIdSource"], "");
        assert_eq!(payload["projectName"], "");

        // 弹窗填写后 storage 优先，并带上名称。
        plugin
            .handle_dialog_message(
                r#"{"op":"selectProject","id":" 77 ","name":"订单中心"}"#,
                &ctx,
            )
            .expect("selectProject");
        let (_, text) = &host.view_messages()[1];
        let payload: serde_json::Value = serde_json::from_str(text).unwrap();
        assert_eq!(payload["projectId"], "77");
        assert_eq!(payload["projectName"], "订单中心");
        assert_eq!(payload["projectIdSource"], "selected");

        // 非法 ID 拒绝，选择保持不变。
        plugin
            .handle_dialog_message(r#"{"op":"selectProject","id":"7/7"}"#, &ctx)
            .expect("selectProject handled");
        let (_, text) = &host.view_messages()[2];
        assert!(text.contains("项目 ID 无效"), "got {text}");
        plugin
            .handle_dialog_message(r#"{"op":"state"}"#, &ctx)
            .expect("state");
        let (_, text) = &host.view_messages()[3];
        let payload: serde_json::Value = serde_json::from_str(text).unwrap();
        assert_eq!(payload["projectId"], "77");

        // 切回占位项即清除选择。
        plugin
            .handle_dialog_message(r#"{"op":"selectProject","id":""}"#, &ctx)
            .expect("selectProject handled");
        let (_, text) = &host.view_messages()[4];
        let payload: serde_json::Value = serde_json::from_str(text).unwrap();
        assert_eq!(payload["projectId"], "");
        assert_eq!(payload["projectIdSource"], "");
    }

    #[test]
    fn push_prefers_selected_project_and_detects_change() {
        let host = openidea_plugin::mock::MockHost::install();
        host.set_project_root(Some("/project"));
        let mut plugin = ApifoxHelper::default();
        let ctx = host.invocation();
        // 弹窗界面上确认的 projectId 是旧值 22，storage 里已是新选的 42。
        plugin
            .handle_dialog_message(
                r#"{"op":"selectProject","id":"42","name":"订单中心"}"#,
                &ctx,
            )
            .expect("selectProject");
        // 界面确认的还是旧设置值 22，但生效项目已是弹窗填的 42：拒绝且不发网络请求。
        plugin
            .handle_dialog_message(
                r#"{"op":"push","projectId":"22","keys":["k1"],"destination":"https://api.apifox.com"}"#,
                &ctx,
            )
            .expect("push handled");
        let (_, text) = &host.view_messages()[1];
        assert!(text.contains("项目已变为 订单中心（ID 42）"), "got {text}");
        assert!(host.requests().is_empty());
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
        let scan = view_json(&host, "scan");
        assert_eq!(scan["type"], "scan");
        let key = scan["items"][0]["key"].as_str().expect("key").to_string();

        // 空 projectId：推送应该在网络调用前失败并提示选项目。
        plugin
            .handle_dialog_message(
                &serde_json::json!({"op":"push","projectId":"","keys":[key]}).to_string(),
                &ctx,
            )
            .expect("push");
        let err = view_json(&host, "error");
        assert!(
            err["message"].as_str().unwrap().contains("请先选择 Apifox 项目"),
            "got {err}"
        );
    }

    #[test]
    fn push_requires_confirmed_destination_and_token_binding() {
        let host = openidea_plugin::mock::MockHost::install();
        host.set_project_root(Some("/project"));
        host.declare_secret(apifox::TOKEN_SECRET);
        set_selected_project("/project", "1", "");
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
        assert!(text.contains("推送地址应为"), "got {text}");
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
        host.set_project_root(Some("/project"));
        set_selected_project("/project", " 12/34 ", "");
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

        set_selected_project("/project", " 123 ", "");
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
        apifox::bind_current("https://api.apifox.com").unwrap();
        host.set_project_root(Some("/project"));
        set_selected_project("/project", "22", "订单中心");
        let mut plugin = ApifoxHelper::default();
        let ctx = host.invocation();

        let messages = [
            r#"{"op":"push","keys":["k1"],"projectId":"11","destination":"https://api.apifox.com"}"#,
            r#"{"op":"push","keys":["k1"],"projectId":"../22","destination":"https://api.apifox.com"}"#,
        ];
        for (index, message) in messages.iter().enumerate() {
            plugin
                .handle_dialog_message(message, &ctx)
                .expect("push handled");
            let (_, text) = &host.view_messages()[index];
            let expected = ["项目已变为 订单中心（ID 22）", "项目 ID 无效"][index];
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
        host.set_project_root(Some("/project"));
        set_selected_project("/project", "42", "");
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
                body: br#"{"data":{"counters":{"endpointCreated":1,"schemaCreated":2,"schemaUpdated":1}}}"#.to_vec(),
            })
        });
        let mut plugin = ApifoxHelper::default();
        let ctx = host.invocation();
        plugin
            .handle_dialog_message(r#"{"op":"scan"}"#, &ctx)
            .expect("scan");
        let scan = view_json(&host, "scan");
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
        let payload = view_json(&host, "pushResult");
        assert_eq!(payload["outcome"], "success");
        assert_eq!(payload["tally"][0]["label"], "接口");
        assert_eq!(payload["tally"][0]["created"], 1);
        assert_eq!(payload["tally"][1]["label"], "数据模型");
        assert_eq!(payload["tally"][1]["created"], 2);
        assert_eq!(payload["tally"][1]["updated"], 1);
        assert_eq!(payload["projects"][0]["outcome"], "success");
        assert_eq!(host.requests().len(), 1);
        assert_eq!(
            host.requests()[0].url,
            "https://api.apifox.com/v1/projects/42/import-openapi"
        );
    }

    #[test]
    fn select_project_survives_corrupt_storage() {
        let host = openidea_plugin::mock::MockHost::install();
        host.set_project_root(Some("/project"));
        let mut plugin = ApifoxHelper::default();
        let ctx = host.invocation();

        // 完全不是 JSON：按未选择处理。
        openidea_plugin::host::storage::set(apifox::PROJECTS_BY_ROOT_KEY, "not-json").unwrap();
        plugin
            .handle_dialog_message(r#"{"op":"state"}"#, &ctx)
            .expect("state");
        let (_, text) = &host.view_messages()[0];
        let payload: serde_json::Value = serde_json::from_str(text).unwrap();
        assert_eq!(payload["projectId"], "");
        assert_eq!(payload["projectIdSource"], "");

        // JSON 里存了格式非法的 id：仍然生效并报 projectIdError，push 拒绝。
        set_selected_project("/project", "7/7", "");
        plugin
            .handle_dialog_message(r#"{"op":"state"}"#, &ctx)
            .expect("state");
        let (_, text) = &host.view_messages()[1];
        let payload: serde_json::Value = serde_json::from_str(text).unwrap();
        assert_eq!(payload["projectId"], "7/7");
        assert_eq!(payload["projectIdSource"], "selected");
        assert!(payload["projectIdError"]
            .as_str()
            .unwrap()
            .contains("单个路径段"));
        plugin
            .handle_dialog_message(
                r#"{"op":"push","projectId":"22","keys":["k1"],"destination":"https://api.apifox.com"}"#,
                &ctx,
            )
            .expect("push handled");
        let (_, text) = &host.view_messages()[2];
        assert!(text.contains("项目 ID 无效"), "got {text}");
    }

    #[test]
    fn pick_project_command_opens_the_project_dialog_and_binds_unbound_token() {
        let host = openidea_plugin::mock::MockHost::install().with_capabilities(&[
            "project.read",
            "storage",
            "secrets",
            "net:api.apifox.com",
        ]);
        host.set_project_root(Some("/project"));
        host.declare_secret(apifox::TOKEN_SECRET);
        host.set_secret(apifox::TOKEN_SECRET, "abc123");
        let mut plugin = ApifoxHelper::default();
        let ctx = host.invocation();
        plugin.run_command("pick-project", &ctx, None).expect("pick-project");
        // 不再用宿主原生列表：「选择 Apifox 项目」命令打开的是插件自己的项目弹窗。
        assert_eq!(host.revealed_views(), vec![PROJECT_DIALOG.to_string()]);
        assert!(host.requests().is_empty());
        // 沿用旧行为：填过令牌但还没绑过地址时，点「选择项目」视为确认官方地址。
        assert_eq!(apifox::bound_origin().as_deref(), Some(apifox::ORIGIN));
    }

    #[test]
    fn test_token_command_reports_inline() {
        let host = openidea_plugin::mock::MockHost::install().with_capabilities(&[
            "storage",
            "secrets",
            "net:api.apifox.com",
        ]);
        host.declare_secret(apifox::TOKEN_SECRET);
        host.set_secret(apifox::TOKEN_SECRET, "abc123");
        host.on_fetch(|req| {
            let body = if req.url.contains("user-teams") {
                r#"{"code":0,"data":[{"id":9,"name":"平台组"}]}"#
            } else {
                r#"{"code":0,"data":[{"id":22,"name":"订单中心","teamId":9},{"id":77,"name":"会员中心","teamId":9}]}"#
            };
            Ok(openidea_plugin::HttpResponse {
                status: 200,
                headers: vec![],
                body: body.as_bytes().to_vec(),
            })
        });
        let mut plugin = ApifoxHelper::default();
        let ctx = host.invocation();
        let err = plugin
            .run_command("test-token", &ctx, None)
            .expect_err("inline message");
        let text = err.to_string();
        assert!(text.contains("✅ 令牌可用：可见 1 个团队、2 个项目"), "got {text}");
        assert!(host.notifications().is_empty());
    }

    #[test]
    fn push_uses_the_stored_selected_project() {
        let host = openidea_plugin::mock::MockHost::install().with_capabilities(&[
            "project.read",
            "storage",
            "secrets",
            "net:api.apifox.com",
        ]);
        host.declare_secret(apifox::TOKEN_SECRET);
        host.set_secret(apifox::TOKEN_SECRET, "abc123");
        apifox::bind_current("https://api.apifox.com").unwrap();
        host.set_project_root(Some("/project"));
        set_selected_project("/project", "77", "订单中心");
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
                body: br#"{"data":{"counters":{"endpointCreated":1,"schemaCreated":2,"schemaUpdated":1}}}"#.to_vec(),
            })
        });
        let mut plugin = ApifoxHelper::default();
        let ctx = host.invocation();
        plugin
            .handle_dialog_message(r#"{"op":"scan"}"#, &ctx)
            .expect("scan");
        let scan = view_json(&host, "scan");
        let key = scan["items"][0]["key"].as_str().expect("key").to_string();

        // 界面确认下拉里选的 77，推送走选中的项目而不是设置的 22。
        plugin
            .handle_dialog_message(
                &serde_json::json!({
                    "op":"push", "projectId":"77", "keys":[key],
                    "destination":"https://api.apifox.com"
                })
                .to_string(),
                &ctx,
            )
            .expect("push handled");
        let payload = view_json(&host, "pushResult");
        assert_eq!(payload["outcome"], "success");
        assert_eq!(payload["projects"][0]["projectId"], "77");
        assert_eq!(payload["projects"][0]["outcome"], "success");
        assert_eq!(
            host.requests()[0].url,
            "https://api.apifox.com/v1/projects/77/import-openapi"
        );
    }

    #[test]
    fn push_reports_partial_import_counters_and_errors() {
        let host = openidea_plugin::mock::MockHost::install().with_capabilities(&[
            "project.read",
            "storage",
            "secrets",
            "net:api.apifox.com",
        ]);
        host.declare_secret(apifox::TOKEN_SECRET);
        host.set_secret(apifox::TOKEN_SECRET, "abc123");
        host.set_project_root(Some("/project"));
        set_selected_project("/project", "42", "订单中心");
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
                body: r#"{"data":{"counters":{"endpointCreated":1,"schemaFailed":2},"errors":[{"message":"部分接口或数据导入失败","code":422}]}}"#.as_bytes().to_vec(),
            })
        });
        let mut plugin = ApifoxHelper::default();
        let ctx = host.invocation();
        plugin
            .handle_dialog_message(r#"{"op":"scan"}"#, &ctx)
            .expect("scan");
        let scan = view_json(&host, "scan");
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
        let payload = view_json(&host, "pushResult");
        assert_eq!(payload["outcome"], "partial");
        assert_eq!(payload["tally"][0]["created"], 1);
        assert_eq!(payload["tally"][1]["failed"], 2);
        assert_eq!(payload["errors"][0], "部分接口或数据导入失败（422）");
        assert_eq!(payload["projects"][0]["outcome"], "partial");
        assert_eq!(payload["projects"][0]["errors"][0], "部分接口或数据导入失败（422）");
    }

    #[test]
    fn selected_project_is_scoped_to_the_ide_project_root() {
        let host = openidea_plugin::mock::MockHost::install();
        host.set_project_root(Some("/workspace/project-a"));
        let mut plugin = ApifoxHelper::default();
        let ctx = host.invocation();
        plugin
            .handle_dialog_message(r#"{"op":"selectProject","id":"77","name":"订单中心"}"#, &ctx)
            .expect("selectProject");
        let (_, text) = &host.view_messages()[0];
        let payload: serde_json::Value = serde_json::from_str(text).unwrap();
        assert_eq!(payload["projectId"], "77");

        // 换一个 IDE 项目：看不到 A 的选择，push 也在联网前拒绝。
        host.set_project_root(Some("/workspace/project-b"));
        let ctx = host.invocation();
        plugin
            .handle_dialog_message(r#"{"op":"state"}"#, &ctx)
            .expect("state");
        let (_, text) = &host.view_messages()[1];
        let payload: serde_json::Value = serde_json::from_str(text).unwrap();
        assert_eq!(payload["projectId"], "");
        assert_eq!(payload["projectIdSource"], "");
        plugin
            .handle_dialog_message(
                r#"{"op":"push","projectId":"77","keys":["k1"],"destination":"https://api.apifox.com"}"#,
                &ctx,
            )
            .expect("push handled");
        let (_, text) = &host.view_messages()[2];
        assert!(text.contains("请先选择 Apifox 项目"), "got {text}");
        assert!(host.requests().is_empty());

        // B 自己选一个再清掉，A 的选择不受影响。
        plugin
            .handle_dialog_message(r#"{"op":"selectProject","id":"88","name":"会员中心"}"#, &ctx)
            .expect("selectProject");
        plugin
            .handle_dialog_message(r#"{"op":"selectProject","id":""}"#, &ctx)
            .expect("clear");
        let (_, text) = &host.view_messages()[4];
        let payload: serde_json::Value = serde_json::from_str(text).unwrap();
        assert_eq!(payload["projectId"], "");

        host.set_project_root(Some("/workspace/project-a"));
        let ctx = host.invocation();
        plugin
            .handle_dialog_message(r#"{"op":"state"}"#, &ctx)
            .expect("state");
        let (_, text) = &host.view_messages()[5];
        let payload: serde_json::Value = serde_json::from_str(text).unwrap();
        assert_eq!(payload["projectId"], "77");
        assert_eq!(payload["projectIdSource"], "selected");
    }

    #[test]
    fn legacy_global_selection_migrates_to_the_first_project_that_reads_it() {
        let host = openidea_plugin::mock::MockHost::install();
        host.set_project_root(Some("/workspace/project-a"));
        openidea_plugin::host::storage::set(
            apifox::LEGACY_PROJECT_KEY,
            r#"{"id":"5","name":"老项目"}"#,
        )
        .unwrap();
        let mut plugin = ApifoxHelper::default();
        let ctx = host.invocation();
        plugin
            .handle_dialog_message(r#"{"op":"state"}"#, &ctx)
            .expect("state");
        let (_, text) = &host.view_messages()[0];
        let payload: serde_json::Value = serde_json::from_str(text).unwrap();
        assert_eq!(payload["projectId"], "5");
        assert_eq!(payload["projectName"], "老项目");
        assert_eq!(
            openidea_plugin::host::storage::get(apifox::LEGACY_PROJECT_KEY).unwrap(),
            None
        );

        // 迁移后的选择只归 A，B 看不到。
        host.set_project_root(Some("/workspace/project-b"));
        let ctx = host.invocation();
        plugin
            .handle_dialog_message(r#"{"op":"state"}"#, &ctx)
            .expect("state");
        let (_, text) = &host.view_messages()[1];
        let payload: serde_json::Value = serde_json::from_str(text).unwrap();
        assert_eq!(payload["projectId"], "");
    }

    #[test]
    fn pick_project_requires_an_open_ide_project() {
        let host = openidea_plugin::mock::MockHost::install();
        host.set_project_root(None);
        let mut plugin = ApifoxHelper::default();
        let ctx = host.invocation();
        let err = plugin
            .run_command("pick-project", &ctx, None)
            .expect_err("no IDE project");
        assert!(
            err.to_string().contains("请先打开一个 IDE 项目"),
            "got {err}"
        );
        assert!(host.requests().is_empty());
        assert!(host.revealed_views().is_empty());
    }

    #[test]
    fn project_dialog_state_shows_the_current_selection_on_reopen() {
        let host = openidea_plugin::mock::MockHost::install()
            .with_capabilities(&["project.read", "storage"]);
        host.set_project_root(Some("/project"));
        let mut plugin = ApifoxHelper::default();
        let ctx = host.invocation();
        plugin
            .handle_project_message(
                r#"{"op":"selectProject","id":"22","name":"订单中心"}"#,
                &ctx,
            )
            .expect("select");
        let (view, text) = host.view_messages().pop().unwrap();
        assert_eq!(view, PROJECT_DIALOG);
        let payload: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(payload["type"], "state");
        assert_eq!(payload["projectId"], "22");
        assert_eq!(payload["projectName"], "订单中心");

        // 重新打开（新一路插件实例）：弹窗初始 state 直接带出当前已选项目。
        let mut reopened = ApifoxHelper::default();
        reopened
            .handle_project_message(r#"{"op":"state"}"#, &ctx)
            .expect("state");
        let (view, text) = host.view_messages().pop().unwrap();
        assert_eq!(view, PROJECT_DIALOG);
        let payload: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(payload["projectId"], "22");
        assert_eq!(payload["projectName"], "订单中心");
        assert_eq!(payload["projectIdSource"], "selected");

        // 另一个 IDE 项目根看不到 /project 的选择。
        host.set_project_root(Some("/other"));
        let ctx = host.invocation();
        reopened
            .handle_project_message(r#"{"op":"state"}"#, &ctx)
            .expect("state");
        let (view, text) = host.view_messages().pop().unwrap();
        assert_eq!(view, PROJECT_DIALOG);
        let payload: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(payload["projectId"], "");
    }

    #[test]
    fn project_dialog_lists_lists_and_can_clear_the_selection() {
        let host = openidea_plugin::mock::MockHost::install().with_capabilities(&[
            "project.read",
            "storage",
            "secrets",
            "net:api.apifox.com",
        ]);
        host.set_project_root(Some("/project"));
        host.declare_secret(apifox::TOKEN_SECRET);
        host.set_secret(apifox::TOKEN_SECRET, "abc123");
        apifox::bind_current(apifox::ORIGIN).unwrap();
        let mut plugin = ApifoxHelper::default();
        let ctx = host.invocation();
        plugin
            .handle_project_message(
                r#"{"op":"selectProject","id":"22","name":"订单中心"}"#,
                &ctx,
            )
            .expect("select");
        // 清除：空 id 即清除当前 IDE 项目的选择。
        plugin
            .handle_project_message(r#"{"op":"selectProject","id":"","name":""}"#, &ctx)
            .expect("clear");
        let (view, text) = host.view_messages().pop().unwrap();
        assert_eq!(view, PROJECT_DIALOG);
        let payload: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(payload["type"], "state");
        assert_eq!(payload["projectId"], "");
        // 清掉后重新打开也不再有选择。
        let mut reopened = ApifoxHelper::default();
        reopened
            .handle_project_message(r#"{"op":"state"}"#, &ctx)
            .expect("state");
        let (_, text) = host.view_messages().pop().unwrap();
        let payload: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(payload["projectId"], "");
        // 非法消息回 error 到项目弹窗，不影响别的视图。
        let err = plugin
            .handle_project_message("not json", &ctx)
            .expect_err("bad message");
        assert!(err.to_string().contains("弹窗消息格式错误"), "got {err}");
    }

    #[test]
    fn dialog_lists_projects_and_teams_for_the_picker() {
        let host = openidea_plugin::mock::MockHost::install().with_capabilities(&[
            "storage",
            "secrets",
            "net:api.apifox.com",
        ]);
        host.declare_secret(apifox::TOKEN_SECRET);
        host.set_secret(apifox::TOKEN_SECRET, "abc123");
        apifox::bind_current("https://api.apifox.com").unwrap();
        host.on_fetch(|req| {
            let body = if req.url.contains("user-teams") {
                r#"{"code":0,"data":[{"id":9,"name":"平台组"}]}"#
            } else {
                r#"{"code":0,"data":[{"id":22,"name":"订单中心","teamId":9}]}"#
            };
            Ok(openidea_plugin::HttpResponse {
                status: 200,
                headers: vec![],
                body: body.as_bytes().to_vec(),
            })
        });
        let mut plugin = ApifoxHelper::default();
        let ctx = host.invocation();
        plugin
            .handle_dialog_message(r#"{"op":"listTeams"}"#, &ctx)
            .expect("listTeams");
        plugin
            .handle_dialog_message(r#"{"op":"listProjects"}"#, &ctx)
            .expect("listProjects");
        let teams = view_json(&host, "teams");
        assert_eq!(teams["items"][0]["id"], "9");
        assert_eq!(teams["items"][0]["name"], "平台组");
        let projects = view_json(&host, "projects");
        assert_eq!(projects["items"][0]["id"], "22");
        assert_eq!(projects["items"][0]["name"], "订单中心");
        assert_eq!(projects["items"][0]["teamId"], "9");
    }

    #[test]
    fn clearing_from_the_dialog_clears_only_the_current_root() {
        let host = openidea_plugin::mock::MockHost::install()
            .with_capabilities(&["project.read", "storage"]);
        host.set_project_root(Some("/project-a"));
        openidea_plugin::host::storage::set(
            apifox::PROJECTS_BY_ROOT_KEY,
            &serde_json::json!({
                "/project-a": {"id": "11", "name": "订单中心"},
                "/project-b": {"id": "22", "name": "订单服务"},
            })
            .to_string(),
        )
        .unwrap();
        let mut plugin = ApifoxHelper::default();
        let ctx = host.invocation();
        // 弹窗里成功提示旁的 × 就是发这条 selectProject 消息（id 为空 = 清除）。
        plugin
            .handle_dialog_message(r#"{"op":"selectProject","id":"","name":""}"#, &ctx)
            .expect("clear");
        let stored: serde_json::Value = serde_json::from_str(
            &openidea_plugin::host::storage::get(apifox::PROJECTS_BY_ROOT_KEY)
                .unwrap()
                .unwrap(),
        )
        .unwrap();
        assert!(stored.get("/project-a").is_none());
        assert_eq!(stored["/project-b"]["id"], "22");

        // 再清一次是幂等的，不报错，也不动别的 IDE 项目。
        plugin
            .handle_dialog_message(r#"{"op":"selectProject","id":"","name":""}"#, &ctx)
            .expect("clear again");
        let stored: serde_json::Value = serde_json::from_str(
            &openidea_plugin::host::storage::get(apifox::PROJECTS_BY_ROOT_KEY)
                .unwrap()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(stored["/project-b"]["id"], "22");
    }

    #[test]
    fn reselecting_after_clear_shows_the_new_choice_on_reopen() {
        let host = openidea_plugin::mock::MockHost::install()
            .with_capabilities(&["project.read", "storage"]);
        host.set_project_root(Some("/project-a"));
        let mut plugin = ApifoxHelper::default();
        let ctx = host.invocation();
        plugin
            .handle_dialog_message(r#"{"op":"selectProject","id":"11","name":"订单中心"}"#, &ctx)
            .expect("select");
        plugin
            .handle_dialog_message(r#"{"op":"selectProject","id":"","name":""}"#, &ctx)
            .expect("clear");
        let last_state = |host: &openidea_plugin::mock::MockHost| -> serde_json::Value {
            let (_, text) = host.view_messages().last().unwrap().clone();
            serde_json::from_str(&text).unwrap()
        };
        assert_eq!(last_state(&host)["projectId"], "");
        plugin
            .handle_dialog_message(r#"{"op":"selectProject","id":"22","name":"订单服务"}"#, &ctx)
            .expect("reselect");
        // 模拟重新打开弹窗：新插件实例 + 再次请求 state，仍返回已选项目。
        let mut reopened = ApifoxHelper::default();
        reopened
            .handle_dialog_message(r#"{"op":"state"}"#, &ctx)
            .expect("state");
        let payload = last_state(&host);
        assert_eq!(payload["projectId"], "22");
        assert_eq!(payload["projectName"], "订单服务");
        assert_eq!(payload["projectIdSource"], "selected");
    }
}
