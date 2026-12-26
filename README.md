# Apifox Helper for OpenIDEA

参照 [Apifox Helper 官方插件](https://plugins.jetbrains.com/plugin/21338-apifox-helper)（JetBrains 商店）做的 OpenIDEA 插件：扫描 Spring Controller 接口（含参数与请求/响应 DTO 模型），勾选后一键推送到 Apifox 项目。

包：`suhaoran.apifox-helper-0.1.3.oiplugin` ｜ 插件 id：`suhaoran.apifox-helper` ｜ API：`^1.25`

## 功能

- **接口扫描**：解析项目里的 Spring MVC Controller（`@RestController` / `@Controller`），提取路径、方法、参数、请求/响应模型；`Result<T>` / `ResponseEntity<T>` 等包装壳自动解包成业务模型
- **可视化选择**：弹出窗口按 Controller 分组展示接口树，支持搜索、勾选、双击跳转源码
- **一键推送**：勾选接口转成 OpenAPI 3.0.1 推送到 Apifox 项目，返回新增/更新/跳过计数
- **多种入口**：快捷键、Tools 菜单、编辑器右键、项目树右键

## 快捷键

| 命令 | macOS | Windows / Linux |
| --- | --- | --- |
| `Apifox Helper: 同步接口到 Apifox` | `Meta+Alt+P`（⌘⌥P） | `Ctrl+Alt+P` |

快捷键可在 **Settings › Keymap** 里改。

## 使用步骤

1. 在 **Settings › 插件 › Apifox Helper** 里填写 `apifox-token`（Apifox 头像 → 账号设置 → API 访问令牌），并在插件设置中填写 Apifox 项目 ID（`projectId`）
2. 打开要同步的 Controller 文件（或选中它所在目录）
3. 快捷键 `⌘⌥P`（Windows/Linux `Ctrl+Alt+P`）/ 右键菜单 **同步接口到 Apifox**，弹出接口选择窗口
4. 核对弹窗顶部显示的 **推送目标**（HTTPS 地址 + Apifox 项目 ID）；首次使用或地址变化后，点旁边按钮把令牌绑定/改绑到该 HTTPS 地址。未绑定、地址不一致或项目 ID 无效时 **OK 不可用**
5. 搜索、勾选要推送的接口（默认当前文件所在模块），点 **OK** 推送；推送结果显示新增/更新/跳过计数

## 设置项

- `projectId`：Apifox 项目 ID（Apifox 项目设置 → 基本设置里查看；弹窗会显示并确认此 ID）
- `apiBaseUrl`：开放 API 地址，只接受 HTTPS（可带端口和简单路径），默认官方 `https://api.apifox.com`；私有化部署改对应地址后要在弹窗里明确改绑令牌
- `endpointOverwriteBehavior` / `schemaOverwriteBehavior`：推送冲突处理（覆盖 / 自动合并 / 保留已有 / 另存新接口）
- `annotationMappings`：自定义映射注解（每行一条 `MyGetMapping=GetMapping`）
- `paramHasParentField`：出入参是否包含父类字段

## 注意事项

- Apifox 访问令牌存在插件 secrets 里（不经设置文件落盘明文）
- 令牌与确认时的 HTTPS origin 绑定；更换 `apiBaseUrl`（包括项目级覆盖）或换令牌后，旧绑定不会自动沿用。弹窗会显示当前推送目标与绑定状态，只有明确改绑后才会发送
- 令牌尚未设置或未绑定到当前目标时，插件不会发出带令牌的请求；推送前插件还会再次核对弹窗确认的地址与当前生效设置
- 弹窗会显示当前生效的 Apifox 项目 ID，推送请求会带上已确认的 ID；若确认后项目 ID 设置变化，插件会在发送前拒绝并提示核对。项目 ID 必须是单个路径段，非法字符会被拒绝
- 弹窗作用域按当前编辑器文件所在模块限定；从项目树目录右键打开则扫该目录
- 私有化部署需额外授予对应地址的网络权限
