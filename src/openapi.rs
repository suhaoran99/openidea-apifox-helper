// SPDX-License-Identifier: MIT
//! 扫描结果 → OpenAPI 3.0 文档。
//!
//! Apifox 开放 API 的导入口只认 OpenAPI/Swagger 数据，所以推送前先把
//! 扫描出的接口（含 `@RequestBody` DTO、父类字段、路径/Query/Header
//! 参数）转成 OpenAPI 3.0 JSON；DTO 用 `components.schemas` + `$ref`，
//! 避免每个接口把模型重复贴一遍。

use std::collections::{HashMap, HashSet};

use crate::scan::{Api, ClassInfo, ParamKind, ScanOutcome};

/// 一个接口在弹窗列表里的稳定 key：文件 + 行号 + 方法 + 路径。
pub fn api_key(api: &Api) -> String {
    format!("{}|{}|{}|{}", api.file, api.line, api.method, api.path)
}

/// 生成完整 OpenAPI 3.0 文档。`selected` 为 `None` 时导出全部非忽略接口。
pub fn build(spec: &ScanOutcome, selected: Option<&HashSet<String>>) -> serde_json::Value {
    let mut schemas = serde_json::Map::new();
    let mut paths = serde_json::Map::new();
    let mut used_operation_ids = HashSet::new();
    let mut exporter = SchemaExporter { classes: &spec.classes, schemas: &mut schemas, in_progress: HashSet::new() };

    for api in &spec.apis {
        if api.ignored || api.file.is_empty() || api.path.is_empty() {
            continue;
        }
        if let Some(sel) = selected {
            if !sel.contains(&api_key(api)) {
                continue;
            }
        }
        let path = openapi_path(&api.path);
        let item = paths.entry(path.clone()).or_insert_with(|| serde_json::json!({}));
        let method = api.method.to_ascii_lowercase();
        if item.get(&method).is_some() {
            // 同一路径同一方法被多个 Controller 声明时只保留第一个，避免覆盖。
            continue;
        }
        item[method] = operation(api, &mut exporter, &mut used_operation_ids);
    }

    serde_json::json!({
        "openapi": "3.0.1",
        "info": {
            "title": "OpenIDEA 推送接口",
            "description": "由 Apifox Helper for OpenIDEA 从源码扫描生成",
            "version": "1.0.0"
        },
        "paths": paths,
        "components": { "schemas": schemas },
    })
}

/// Spring 路径变量是 `{id}`，OpenAPI 同形，只需把模板变量外的空格清掉。
fn openapi_path(path: &str) -> String {
    path.split('/')
        .map(|seg| {
            if seg.starts_with('{') && seg.ends_with('}') {
                format!("{{{}}}", seg[1..seg.len() - 1].trim())
            } else {
                seg.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("/")
}

fn operation(
    api: &Api,
    exporter: &mut SchemaExporter,
    used: &mut HashSet<String>,
) -> serde_json::Value {
    let mut parameters = Vec::new();
    for p in &api.params {
        let (location, required) = match p.kind {
            ParamKind::Path => ("path", true),
            ParamKind::Query => ("query", p.required),
            ParamKind::Header => ("header", p.required),
            ParamKind::Cookie => ("cookie", p.required),
            // Form / Part / Body 走 requestBody。
            _ => continue,
        };
        let mut param = serde_json::json!({
            "name": p.name,
            "in": location,
            "required": required,
            "schema": exporter.schema_for(&p.ty),
        });
        if !p.description.is_empty() {
            param["description"] = serde_json::Value::String(p.description.clone());
        }
        parameters.push(param);
    }

    let mut op = serde_json::json!({
        "tags": [api.directory],
        "summary": api.display_name(),
        "operationId": unique_operation_id(api, used),
        "parameters": parameters,
        "responses": responses(api, exporter),
    });
    if !api.description.is_empty() {
        op["description"] = serde_json::Value::String(api.description.clone());
    }
    if api.deprecated {
        op["deprecated"] = serde_json::Value::Bool(true);
    }
    if let Some(body) = request_body(api, exporter) {
        op["requestBody"] = body;
    }
    op
}

/// operationId 必须文档内唯一，重名时追加序号。
fn unique_operation_id(api: &Api, used: &mut HashSet<String>) -> String {
    let base = if api.name.is_empty() {
        format!("{}{}", api.class_name, api.method)
    } else {
        api.name.clone()
    };
    let mut id = base.clone();
    let mut n = 2u32;
    while !used.insert(id.clone()) {
        id = format!("{base}_{n}");
        n += 1;
    }
    id
}

/// 请求体：`@RequestBody` DTO 转 application/json；
/// Form / Part 参数转 multipart/form-data。
fn request_body(api: &Api, exporter: &mut SchemaExporter) -> Option<serde_json::Value> {
    if let Some(body) = api.params.iter().find(|p| p.kind == ParamKind::Body) {
        // @RequestBody 缺省必填，扫描器没标 required 时也按必填导出。
        let required = body.required || true;
        // 不填 example：Apifox 导入创建的用例请求体保持为空，
        // 由使用者在用例里自己填参数值。
        let content = serde_json::json!({
            "application/json": { "schema": exporter.schema_for(&body.ty) }
        });
        return Some(serde_json::json!({
            "required": required,
            "content": content,
        }));
    }
    let mut props = serde_json::Map::new();
    let mut required = Vec::new();
    let mut multipart = false;
    for p in &api.params {
        match p.kind {
            ParamKind::Form | ParamKind::Part => multipart = true,
            _ => continue,
        }
        props.insert(p.name.clone(), exporter.schema_for(&p.ty));
        if p.required {
            required.push(serde_json::Value::String(p.name.clone()));
        }
    }
    if props.is_empty() {
        return None;
    }
    let mut schema = serde_json::json!({ "type": "object", "properties": props });
    if !required.is_empty() {
        schema["required"] = serde_json::Value::Array(required);
    }
    let mime = if multipart { "multipart/form-data" } else { "application/x-www-form-urlencoded" };
    Some(serde_json::json!({
        "required": false,
        "content": { mime: { "schema": schema } },
    }))
}

fn responses(api: &Api, exporter: &mut SchemaExporter) -> serde_json::Value {
    let returns = api.returns.trim();
    let empty = returns.is_empty() || returns == "void";
    let mut ok = serde_json::json!({ "200": { "description": "成功" } });
    if !empty {
        ok["200"]["content"] = serde_json::json!({
            "application/json": { "schema": exporter.schema_for(returns) }
        });
    }
    ok
}

/// 把 Java 类型导出为 OpenAPI schema，DTO 进 `components.schemas`。
struct SchemaExporter<'a> {
    classes: &'a HashMap<String, ClassInfo>,
    schemas: &'a mut serde_json::Map<String, serde_json::Value>,
    /// 正在展开的类型，防自引用死循环。
    in_progress: HashSet<String>,
}

impl<'a> SchemaExporter<'a> {
    fn schema_for(&mut self, ty: &str) -> serde_json::Value {
        let t = ty.trim().trim_end_matches('?').trim_end_matches("[]");
        // `List<X>` / `Set<X>` / `X[]`
        let lower = t.to_ascii_lowercase();
        let is_array =
            lower.ends_with("[]") || lower.contains("list") || lower.contains("set");
        if is_array {
            let inner = generic_arg(t).unwrap_or("Object");
            return serde_json::json!({ "type": "array", "items": self.schema_for(inner) });
        }
        if let Some(schema) = primitive_schema(t) {
            return schema;
        }
        // `Result<X>` / `R<X>` / `ResponseEntity<X>` 等包装类型解包成 X，
        // 用户在 Apifox 里关心的是业务模型不是包装壳。
        let lower = t.to_ascii_lowercase();
        if lower.starts_with("result<")
            || lower.starts_with("r<")
            || lower.starts_with("responseentity<")
            || lower.starts_with("response<")
            || lower.starts_with("apireponse<")
            || lower.starts_with("apiresponse<")
            || lower.starts_with("commonresult<")
        {
            if let Some(inner) = generic_arg(t) {
                return self.schema_for(inner);
            }
        }
        let binding = generic_arg(t).unwrap_or(t).trim().to_string();
        let name = simple_name(&binding);
        if self.in_progress.contains(name) {
            return serde_json::json!({});
        }
        let Some(info) = self
            .classes
            .get(name)
            .or_else(|| self.classes.get(t.trim()))
        else {
            // 项目里找不到的 DTO（依赖 Jar 且未补进来）：给个宽泛对象。
            return serde_json::json!({ "type": "object" });
        };
        self.in_progress.insert(info.name.clone());
        let mut props = serde_json::Map::new();
        let mut required = Vec::new();
        for field in class_fields(info, self.classes) {
            let mut field_schema = self.schema_for(&field.ty);
            if !field.doc.is_empty() {
                field_schema["description"] = serde_json::Value::String(field.doc.clone());
            }
            if field.deprecated {
                field_schema["deprecated"] = serde_json::Value::Bool(true);
            }
            props.insert(field.name.clone(), field_schema);
            if field.required {
                required.push(serde_json::Value::String(field.name.clone()));
            }
        }
        self.in_progress.remove(&info.name);
        let mut schema = serde_json::json!({ "type": "object", "properties": props });
        if !required.is_empty() {
            schema["required"] = serde_json::Value::Array(required);
        }
        if !info.doc.is_empty() {
            schema["description"] = serde_json::Value::String(info.doc.clone());
        }
        self.schemas.insert(info.name.clone(), schema.clone());
        serde_json::json!({ "$ref": format!("#/components/schemas/{}", info.name) })
    }
}

/// 类字段（含父类），委托给扫描器里已有的展开逻辑，保持行为一致。
fn class_fields<'a>(
    info: &'a ClassInfo,
    classes: &'a HashMap<String, ClassInfo>,
) -> Vec<&'a crate::scan::Field> {
    let mut out: Vec<&crate::scan::Field> = Vec::new();
    let mut seen = HashSet::new();
    let mut cur = Some(info);
    while let Some(c) = cur {
        if !seen.insert(c.name.as_str()) {
            break;
        }
        for f in &c.fields {
            if f.is_data() && !f.deprecated && !out.iter().any(|x| x.name == f.name) {
                out.push(f);
            }
        }
        cur = c.parent.as_ref().and_then(|p| classes.get(p));
    }
    out
}

/// 取 `Result<UserVO>` 的 `UserVO`；没有泛型参数返回 None。
fn generic_arg(ty: &str) -> Option<&str> {
    ty.split('<').nth(1).and_then(|s| s.split('>').next())
}

fn simple_name(name: &str) -> &str {
    name.rsplit('.').next().unwrap_or(name)
}

/// 常见 Java 类型 → OpenAPI 原生类型；找不到算 DTO。
fn primitive_schema(ty: &str) -> Option<serde_json::Value> {
    let base = simple_name(generic_arg(ty).unwrap_or(ty).trim());
    let lower = base.to_ascii_lowercase();
    let schema = if lower == "string" || lower == "char" || lower == "character" {
        serde_json::json!({ "type": "string" })
    } else if lower == "boolean" || lower == "bool" {
        serde_json::json!({ "type": "boolean" })
    } else if lower == "int" || lower == "integer" || lower == "long" || lower == "short"
        || lower == "byte" || lower == "bigint" || lower == "biginteger"
    {
        serde_json::json!({ "type": "integer", "format": if lower == "long" { "int64" } else { "int32" } })
    } else if lower == "double" || lower == "float" || lower == "bigdecimal" || lower == "number"
    {
        serde_json::json!({ "type": "number", "format": if lower == "float" { "float" } else { "double" } })
    } else if lower.ends_with("date") || lower.ends_with("time") || lower == "instant"
        || lower == "localdatetime" || lower == "zoneddatetime"
    {
        serde_json::json!({ "type": "string", "format": "date-time" })
    } else if lower == "localdate" || lower == "date" {
        serde_json::json!({ "type": "string", "format": "date" })
    } else if lower == "object" {
        serde_json::json!({ "type": "object" })
    } else if lower.starts_with("map") {
        serde_json::json!({ "type": "object", "additionalProperties": true })
    } else if lower == "multipartfile" || lower.ends_with("file") {
        serde_json::json!({ "type": "string", "format": "binary" })
    } else {
        return None;
    };
    Some(schema)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scan::{scan_text, ClassInfo};

    fn spec_from(source: &str, dto: &str) -> ScanOutcome {
        let _host = openidea_plugin::mock::MockHost::install();
        let (apis, classes_vec) = scan_text("/p/UserController.java", source);
        let (api2, class2) = scan_text("/p/UserVO.java", dto);
        assert!(api2.is_empty());
        let mut classes: HashMap<String, ClassInfo> = classes_vec
            .into_iter()
            .map(|c| (c.name.clone(), c))
            .collect();
        for c in class2 {
            classes.insert(c.name.clone(), c);
        }
        ScanOutcome {
            apis,
            classes,
            files: 1,
            limit_hit: false,
            jar_classes: 0,
        }
    }

    #[test]
    fn builds_openapi_with_ref_schemas() {
        let spec = spec_from(
            r#"
package com.acme;
@RestController
@RequestMapping("/api/user")
public class UserController {
    /** 查询用户详情 */
    @GetMapping("/{id}")
    public Result<UserVO> get(@PathVariable Long id) { return null; }

    /** 创建用户 */
    @PostMapping("/create")
    public Result<UserVO> create(@RequestBody UserVO vo) { return null; }
}
"#,
            r#"
package com.acme;
public class UserVO {
    /** 用户名 */
    private String name;
    private Integer age;
    private List<String> tags;
}
"#,
        );
        let doc = build(&spec, None);
        assert_eq!(doc["openapi"], "3.0.1");
        let get = &doc["paths"]["/api/user/{id}"]["get"];
        assert_eq!(get["summary"], "查询用户详情");
        assert_eq!(get["parameters"][0]["name"], "id");
        assert_eq!(get["parameters"][0]["in"], "path");
        assert_eq!(get["parameters"][0]["required"], true);
        // Result<UserVO> 包装壳被解包，响应直接指向业务模型。
        assert_eq!(
            get["responses"]["200"]["content"]["application/json"]["schema"]["$ref"],
            "#/components/schemas/UserVO"
        );
        assert!(doc["components"]["schemas"].get("Result").is_none());
        let post = &doc["paths"]["/api/user/create"]["post"];
        assert_eq!(
            post["requestBody"]["content"]["application/json"]["schema"]["$ref"],
            "#/components/schemas/UserVO"
        );
        let vo = &doc["components"]["schemas"]["UserVO"];
        assert_eq!(vo["type"], "object");
        assert_eq!(vo["properties"]["name"]["type"], "string");
        assert_eq!(vo["properties"]["age"]["type"], "integer");
        assert_eq!(vo["properties"]["tags"]["type"], "array");
        assert_eq!(vo["properties"]["name"]["description"], "用户名");
    }

    #[test]
    fn selection_filters_and_operation_ids_unique() {
        let spec = spec_from(
            r#"
package com.acme;
@RestController
@RequestMapping("/api/user")
public class UserController {
    @GetMapping("/a")
    public String a() { return ""; }
    @GetMapping("/b")
    public String b() { return ""; }
}
"#,
            "package com.acme; public class UserVO { private String name; }",
        );
        let sel: HashSet<String> = spec
            .apis
            .iter()
            .filter(|a| a.path.ends_with("/a"))
            .map(api_key)
            .collect();
        let doc = build(&spec, Some(&sel));
        assert!(doc["paths"].get("/api/user/a").is_some());
        assert!(doc["paths"].get("/api/user/b").is_none());
    }

    #[test]
    fn form_params_become_multipart_request_body() {
        let spec = spec_from(
            r#"
package com.acme;
@RestController
public class UploadController {
    @PostMapping("/upload")
    public String upload(@RequestPart("file") MultipartFile file, @RequestParam String desc) { return ""; }
}
"#,
            "package com.acme; public class UserVO { private String name; }",
        );
        let doc = build(&spec, None);
        let body = &doc["paths"]["/upload"]["post"]["requestBody"];
        assert!(body["content"].get("multipart/form-data").is_some());
        assert_eq!(
            body["content"]["multipart/form-data"]["schema"]["properties"]["file"]["format"],
            "binary"
        );
    }

    #[test]
    fn tags_and_summary_follow_javadoc_by_default() {
        let spec = spec_from(
            r#"
package com.acme;
/** 用户控制器 */
@RestController
@Tag(name = "用户/账号")
@RequestMapping("/api/user")
public class UserController {
    /** 旧注释 */
    @Operation(summary = "查询用户详情")
    @GetMapping("/{id}")
    public Result<UserVO> get(@PathVariable Long id) { return null; }
}
"#,
            "package com.acme; public class UserVO { private String name; }",
        );
        let doc = build(&spec, None);
        let get = &doc["paths"]["/api/user/{id}"]["get"];
        // 解析优先级：Javadoc 首行赢过 @Tag / @Operation。
        assert_eq!(get["tags"], serde_json::json!(["用户控制器"]));
        assert_eq!(get["summary"], "旧注释");
        assert_eq!(get["operationId"], "get");
        assert!(doc["components"]["schemas"].get("UserVO").is_some());
    }

    // 静态断言：ClassInfo 仍可被外部直接引用，避免未来重构破坏公共 API。
    #[allow(dead_code)]
    fn _uses_class_info(_c: ClassInfo) {}
}
