# Apifox Helper

把 Spring Controller 里的接口、参数和请求 / 响应 DTO 模型扫描出来，在弹窗里勾选，再一键推送到 Apifox 项目。

不用再手抄接口路径或对照 DTO 写文档：Apifox Helper 读取项目源码，生成 OpenAPI 3.0.1，并把选中的接口交给 Apifox。

## 能做什么

- **扫描接口**：识别 Spring MVC `@RestController` / `@Controller`，提取请求方法、路径、参数以及请求 / 响应模型
- **展开业务模型**：`Result<T>`、`ResponseEntity<T>` 等接口包装自动解包，保留业务 DTO 的字段结构
- **可视化选择**：按 Controller 分组的接口树，支持搜索、勾选和双击跳回源码
- **一键推送**：将选中接口转换为 OpenAPI 3.0.1 提交到 Apifox，完成后显示新增 / 更新 / 跳过数量

## 怎么用

1. 打开包含 Spring Controller 的 OpenIDEA 项目
2. 在 **Settings › Plugins › Apifox Helper** 中填写 Apifox API 访问令牌（Apifox 头像 → 账号设置 → API 访问令牌）和目标项目 ID
3. 打开要同步的 Controller 文件，或选中它所在目录，然后按 `⌘⌥P`（macOS）/ `Ctrl+Alt+P`（Windows / Linux），或使用右键菜单 / **Tools** 菜单里的 **Apifox Helper: 同步接口到 Apifox**
4. 在弹窗顶部核对 **推送目标**（HTTPS 地址 + Apifox 项目 ID）。首次使用或地址变化后，按提示把令牌绑定 / 改绑到该 HTTPS 地址
5. 搜索、勾选要推送的接口，点 **OK** 发送

弹窗从当前编辑器打开时默认限定在当前文件所在模块；从项目树目录右键打开时扫描该目录。

## 快捷键与入口

| 命令 | macOS | Windows / Linux |
| --- | --- | --- |
| `Apifox Helper: 同步接口到 Apifox` | `Meta+Alt+P`（`⌘⌥P`） | `Ctrl+Alt+P` |

也可以在编辑器右键菜单、项目树右键菜单或 **Tools** 菜单中运行；快捷键可在 **Settings › Keymap** 中修改。

## 设置项

- `projectId`：目标 Apifox 项目 ID
- `apiBaseUrl`：Apifox 开放 API 地址，默认 `https://api.apifox.com`；只接受 HTTPS，可带端口和简单路径
- `endpointOverwriteBehavior` / `schemaOverwriteBehavior`：推送冲突处理（覆盖 / 自动合并 / 保留已有 / 另存新接口）
- `annotationMappings`：自定义映射注解，每行一条 `MyGetMapping=GetMapping`
- `paramHasParentField`：出入参是否包含父类字段

## 令牌安全

- Apifox 访问令牌保存在插件 secrets 中，不会以明文写入设置文件
- 令牌与确认时的 HTTPS origin 绑定；更换 `apiBaseUrl` 或令牌后，需要在弹窗里明确改绑
- 弹窗会显示当前推送目标和绑定状态；令牌未设置、未绑定或目标不一致时，**OK** 不可用，插件也不会发送带令牌的请求
- 推送前会再次核对弹窗确认的地址与当前生效设置
- 弹窗显示当前生效的 Apifox 项目 ID，推送请求会带上已确认的 ID；项目 ID 设置变化时会在发送前拒绝，且项目 ID 必须是单个路径段
- 私有化部署地址需要额外授予对应域名的网络权限

## 权限

- `project.read`：读取项目源码，解析接口与模型
- `storage`：保存令牌绑定信息与扫描缓存
- `secrets`：保存 Apifox 访问令牌
- `net:api.apifox.com`：向官方 Apifox API 推送（私有化地址另外授权）

需要 OpenIDEA 插件 API `^1.25`。
