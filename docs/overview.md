# Apifox Helper

把 Spring Controller 里的接口、参数和请求 / 响应 DTO 模型扫描出来，在弹窗里勾选，再一键推送到 Apifox 项目。

不用再手抄接口路径或对照 DTO 写文档：Apifox Helper 读取项目源码，生成 OpenAPI 3.0.1，并把选中的接口交给 Apifox。

## 能做什么

- **扫描接口**：识别 Spring MVC `@RestController` / `@Controller`，提取请求方法、路径、参数以及请求 / 响应模型
- **展开业务模型**：`Result<T>`、`ResponseEntity<T>` 等接口包装自动解包，保留业务 DTO 的字段结构
- **可视化选择**：按 Controller 分组的接口树，支持搜索、勾选和双击跳回源码
- **一键推送**：将选中接口转换为 OpenAPI 3.0.1 提交到 Apifox，完成后显示结果（成功 / 部分失败 / 失败 / 无变更）以及按类型统计的新增 / 更新 / 忽略 / 失败数量

## 怎么用

1. 打开包含 Spring Controller 的 OpenIDEA 项目
2. 在 **Settings › Plugins › Apifox Helper** 中填写 Apifox API 访问令牌（页面底部的 Secrets 区；Apifox 头像 → 账号设置 → API 访问令牌）；在命令面板运行 **Apifox Helper: 测试访问令牌** 确认，再运行 **Apifox Helper: 选择 Apifox 项目** 打开项目弹窗选一个 Apifox 项目（弹窗顶部显示当前 IDE 项目已选的项目；选择只对当前 IDE 项目生效，其他项目需各自选择）
3. 打开要同步的 Controller 文件，或选中它所在目录，然后按 `⌘⌥P`（macOS）/ `Ctrl+Alt+P`（Windows / Linux），或使用右键菜单 / **Tools** 菜单里的 **Apifox Helper: 同步接口到 Apifox**
4. 在弹窗顶部核对 **推送目标**（固定为官方 HTTPS 地址 `https://api.apifox.com`）。首次使用或旧版本绑定过其他地址时，按提示把令牌绑定到该地址
5. 勾选接口后点 **OK**；还没选过 Apifox 项目时会先弹出 **选择 Apifox 项目** 窗口：在左侧团队 / 项目树里搜索或刷新（列表拉取失败时可手动填写项目 ID），选中项目后点「推送」，插件记下选择并继续本次推送。顶部「项目」显示当前已选的 Apifox 项目；再次打开会直接显示已记住的项目，点旁边的 **更换** 重选，点项目名旁的 **×** 清除选择（清除后推送前会重新选择）
6. 推送完成后弹窗显示 **推送结果**：成功 / 部分失败 / 失败 / 无变更，以及按类型（接口、数据模型、接口目录、数据模型目录）统计的**新增 / 更新 / 忽略 / 失败**数量与 Apifox 返回的导入报错

弹窗从当前编辑器打开时默认限定在当前文件所在模块；从项目树目录右键打开时扫描该目录。

## 快捷键与入口

| 命令 | macOS | Windows / Linux |
| --- | --- | --- |
| `Apifox Helper: 同步接口到 Apifox` | `Meta+Alt+P`（`⌘⌥P`） | `Ctrl+Alt+P` |

也可以在编辑器右键菜单、项目树右键菜单或 **Tools** 菜单中运行；快捷键可在 **Settings › Keymap** 中修改。

## 设置项

- 插件设置都在 **Apifox Helper** 设置页：冲突处理字段在这一页，访问令牌输入在页底 Secrets 区；**Apifox Helper: 选择 Apifox 项目** / **Apifox Helper: 测试访问令牌** 在命令面板运行
- 插件只支持公网 Apifox，固定使用官方地址 `https://api.apifox.com`，不提供私有化部署地址配置
- **Apifox Helper: 选择 Apifox 项目**：打开「选择 Apifox 项目」弹窗；顶部显示当前已选项目（名字旁的 **×** 可清除），下方按团队列出项目供选择 / 更换。选择按当前 IDE 项目根路径保存在插件本地，只对当前项目生效
- `endpointOverwriteBehavior` / `schemaOverwriteBehavior`：推送冲突处理（覆盖 / 自动合并 / 保留已有 / 另存新接口）
- `annotationMappings`：自定义映射注解，每行一条 `MyGetMapping=GetMapping`
- `paramHasParentField`：出入参是否包含父类字段
- 项目根目录的 `.apifox-helper.properties` 可覆盖接口目录 / 名称 / 描述的默认解析（支持官方规则子集：`folder.name`、`api.name`、`method.description`、`ignore`、`class.prefix.path`；`#tag` 读 Javadoc 标签、`@注解#属性` 读注解值，详见 [README](https://github.com/suhaoran99/openidea-apifox-helper#解析规则)）

## 令牌安全

- Apifox 访问令牌保存在插件 secrets 中，不会以明文写入设置文件
- 令牌与固定官方地址 `https://api.apifox.com` 绑定；换令牌或旧版本曾绑到其他地址时，需要在弹窗里明确改绑
- 弹窗会显示当前推送目标和绑定状态；令牌未设置、未绑定或目标不一致时，**OK** 不可用，推送与团队 / 项目列表请求不会发出；**Apifox Helper: 测试访问令牌** 只向固定官方地址发送令牌做校验；没选过项目时点 **OK** 会先弹出选择 Apifox 项目的窗口
- 推送前会再次核对弹窗确认的地址是否为官方地址
- 弹窗显示当前生效的 Apifox 项目 ID，推送请求会带上已确认的 ID；确认后项目选择发生变化时会在发送前拒绝，且项目 ID 必须是单个路径段

## 权限

- `project.read`：只读扫描当前 IDE 项目的源码，解析 Spring Controller 接口与 DTO 模型
- `storage`：在插件本地保存已选 Apifox 项目、令牌绑定状态和扫描作用域
- `secrets`：通过系统安全存储保管 Apifox 访问令牌
- `net:api.apifox.com`：向固定官方地址 `https://api.apifox.com` 发送令牌校验、团队 / 项目列表与 OpenAPI 导入请求

不申请 `net:ask`、`process` 或其他权限，不访问用户填写的其他地址。

需要 OpenIDEA 插件 API `^1.25`。
