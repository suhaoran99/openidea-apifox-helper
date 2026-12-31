# Apifox Helper for OpenIDEA

参照 [Apifox Helper 官方插件](https://plugins.jetbrains.com/plugin/21338-apifox-helper)（JetBrains 商店）做的 OpenIDEA 插件：扫描 Spring Controller 接口（含参数与请求/响应 DTO 模型），勾选后一键推送到 Apifox 项目。

包：`suhaoran.apifox-helper-1.0.1.oiplugin` ｜ 插件 id：`suhaoran.apifox-helper` ｜ API：`^1.25`

## 功能

- **接口扫描**：解析项目里的 Spring MVC Controller（`@RestController` / `@Controller`），提取路径、方法、参数、请求/响应模型；`Result<T>` / `ResponseEntity<T>` 等包装壳自动解包成业务模型
- **按名称选项目**：命令面板运行 **Apifox Helper: 选择 Apifox 项目**（或主弹窗顶部「更换」）打开「选择 Apifox 项目」弹窗，顶部显示当前 IDE 项目已选的 Apifox 项目。弹窗按团队列出账号下的项目供搜索/选择（列表通过 Apifox 网页端接口 `/api/v1/user-teams`、`/api/v1/user-projects` 获取；拉取失败时可手填项目 ID）。选过的项目存在插件本地并按 IDE 项目根路径分开保存（只对当前项目生效，别的 IDE 项目不共用）。主弹窗里没选过项目时，点 OK 也会先弹出同一个项目选择窗口，点「推送」后记下选择并继续本次推送
- **记住并管理已选项目**：再次打开项目弹窗、或主弹窗顶部「项目」旁，都直接显示当前 IDE 项目记住的 Apifox 项目；主弹窗里点 **更换** 可重选（不会立刻推送）。选中项目名旁有 **×**，点它清掉当前项目的选择（清掉后推送前会重新选），干净地回到「未选择」状态
- **只走官方地址**：固定使用公网 Apifox（`https://api.apifox.com`），不支持私有化部署；命令面板 **Apifox Helper: 测试访问令牌** 一键校验
- **可视化选择**：弹出窗口按 Controller 分组展示接口树，支持搜索、勾选、双击跳转源码
- **一键推送**：勾选接口转成 OpenAPI 3.0.1 推送到 Apifox 项目，完成后显示结果（成功 / 部分失败 / 失败 / 无变更）以及按类型统计的新增 / 更新 / 忽略 / 失败数量
- **多种入口**：快捷键、Tools 菜单、编辑器右键、项目树右键

## 快捷键

| 命令 | macOS | Windows / Linux |
| --- | --- | --- |
| `Apifox Helper: 同步接口到 Apifox` | `Meta+Alt+P`（⌘⌥P） | `Ctrl+Alt+P` |

快捷键可在 **Settings › Keymap** 里改。

## 使用步骤

1. 在 **Settings › 插件 › Apifox Helper** 里填写 `apifox-token`（页面底部的 Secrets 区；Apifox 头像 → 账号设置 → API 访问令牌）；命令面板运行 **Apifox Helper: 测试访问令牌** 确认可用，再运行 **Apifox Helper: 选择 Apifox 项目** 打开项目弹窗选一个 Apifox 项目（也可在接口弹窗里选）
2. 打开要同步的 Controller 文件（或选中它所在目录）
3. 快捷键 `⌘⌥P`（Windows/Linux `Ctrl+Alt+P`）/ 右键菜单 **同步接口到 Apifox**，弹出接口选择窗口
4. 核对弹窗顶部的 **推送目标**（HTTPS 地址）；首次使用先点按钮把令牌绑定到该地址。未绑定时点按钮绑定；未绑定或地址不一致时 **OK 不可用**
5. 搜索、勾选要推送的接口（默认当前文件所在模块），点 **OK**。没选过 Apifox 项目时会先弹出**选择 Apifox 项目**窗口：在左侧团队 / 项目树里搜索或刷新，选中项目后点 **推送**，插件会记下选择并继续本次推送；列表拉取失败时可在右侧手动填写项目 ID。顶部「项目」显示当前已选的 Apifox 项目；点旁边的 **更换** 重选，点 **×** 清除选择（清除后推送前会重新选）
6. 推送完成后弹窗显示 **推送结果**：成功 / 部分失败 / 失败 / 无变更，以及按类型（接口、数据模型、接口目录、数据模型目录）统计的 **新增 / 更新 / 忽略 / 失败** 数量；Apifox 返回的导入报错也会列出

> 推送结果里的「忽略」表示 Apifox 上没有新增也没有更新、且未报错；若新增和更新都为 0 且没有错误，说明 Apifox 判定内容与线上一致。

## 设置项

**Settings › 插件 › Apifox Helper** 直接就是设置页（`apifox-token` 输入在页底 Secrets 区）：

- `endpointOverwriteBehavior` / `schemaOverwriteBehavior`：匹配到相同接口 / 数据模型时（智能合并 / 覆盖 / 保留已有 / 新建）
- `annotationMappings`：自定义映射注解（每行一条 `MyGetMapping=GetMapping`）
- `paramHasParentField`：出入参是否包含父类字段

以下两个命令在**命令面板**运行：

- **Apifox Helper: 选择 Apifox 项目**：打开「选择 Apifox 项目」弹窗，顶部显示当前 IDE 项目已选的 Apifox 项目（名字旁的 **×** 可清除），下方按团队列出项目供选择 / 更换；选过的项目按当前 IDE 项目根路径保存在插件本地，只对当前项目生效
- **Apifox Helper: 测试访问令牌**：用当前设置验证令牌，显示可见的团队 / 项目数

## 解析规则

- 默认解析优先级：**Javadoc** > **`//` 注释** > **注解** > **类名 / 方法名**
  - 接口目录（`@Tag` 等）：类 Javadoc 首行 → `//` 注释首行 → `@Tag(name)` → `@Api(tags)` 首值 → 类名
  - 接口名称：方法 Javadoc 首行 → `//` 注释首行 → `@ApiOperation(value)` / `@Operation(summary)` → 方法名
  - 接口描述：注释去掉首行后的剩余正文 → `@ApiOperation(notes)` / `@Operation(description)`
  - `@ApiIgnore` / `@Hidden` 的接口不上传
- 可在项目根目录放 `.apifox-helper.properties`（与官方 Apifox Helper 同名同格式）覆盖默认解析。支持这些键，写法与官方一致：
  - `folder.name`：接口目录，例如 `folder.name=@Tag#name` 或 `folder.name=#folder`
  - `api.name`：接口名称，例如 `api.name=@Operation#summary` 或 `api.name=#api.name`
  - `method.description`（旧名 `method.doc`）：接口描述
  - `ignore`：命中则忽略该接口，例如 `ignore=#ignore`（Javadoc 写 `@ignore`），也支持 `ignore=@Deprecated` 这种按注解是否存在的写法
  - `class.prefix.path`：类级统一路径前缀，例如 `class.prefix.path=/context`
  - 规则值：`#tag` 读 Javadoc 标签（标签后的文字），`@注解#属性` 读注解属性值，`@注解` 判断注解存在，其余按字面量；支持 `\` 续行
- 尚未支持官方配置里的 `groovy:` 脚本、`key[filter]` 条件规则、`api.tags`、`properties.additional` / RemoteConfig 和模块级配置文件

## 注意事项

- Apifox 访问令牌存在插件 secrets 里（不经设置文件落盘明文）
- 令牌与固定官方地址 `https://api.apifox.com` 绑定；换令牌或旧版本曾把令牌绑到其他地址时，旧绑定不会自动沿用。弹窗会显示当前推送目标与绑定状态，只有明确改绑后才会发送
- 推送、拉取团队 / 项目列表前都会检查令牌是否已绑定到官方地址；未绑定或绑定地址不一致时不会发出这些请求，需要在弹窗里明确改绑。**Apifox Helper: 测试访问令牌** 只把令牌发到同一个固定官方地址做校验；推送前插件还会再次核对弹窗确认的地址
- 选过的 Apifox 项目按当前 IDE 项目根路径分别保存在插件本地 storage：只对当前项目生效，别的 IDE 项目不共用；项目弹窗和接口弹窗里选的都按此规则保存。升级前存的全局选择会在某个项目打开后首次读取时归到该项目并删除全局值。
- 项目 / 团队列表走 Apifox 网页端内部接口（`/api/v1/user-teams`、`/api/v1/user-projects`），Apifox 可能随时调整；项目列表失效时在项目弹窗或接口弹窗选择器里手填项目 ID 即可继续推送。推送请求会带上已确认的项目，确认后项目选择有变化会在发送前拒绝并提示核对
- 弹窗作用域按当前编辑器文件所在模块限定；从项目树目录右键打开则扫该目录

## 权限

- `project.read`：只读扫描当前 IDE 项目的源码，解析 Spring Controller 接口与 DTO 模型
- `storage`：在插件本地保存已选 Apifox 项目、令牌绑定状态和扫描作用域
- `secrets`：通过系统安全存储保管 Apifox 访问令牌
- `net:api.apifox.com`：向固定官方地址 `https://api.apifox.com` 发送令牌校验、团队 / 项目列表与 OpenAPI 导入请求

不申请 `net:ask`、`process` 或其他权限，不访问用户填写的其他地址。
