# [Bug] 插件 web dialog 在 Windows 上键盘输入失效，点击后恢复（WebView2 / Chromium 158）

> 上游 issue 草稿，目标仓库：`l0ng-ai/openidea`
> 提交人身份：插件作者（suhaoran.apifox-helper / suhaoran.api-search 维护者）
> 状态：草稿，待补充具体 Windows 版本号与 WebView2 Runtime 版本后提交

---

### Before you start

- [x] 我搜索过 [existing issues](https://github.com/l0ng-ai/openidea/issues?q=is%3Aissue)，未发现相同问题
- [x] 我在最新 release 上复现（0.1.57 → 0.1.62 跨版本均复现，详见环境）

### Environment

```text
OpenIDEA: 0.1.57 ~ 0.1.62（跨多个版本持续复现）
OS: Windows 11【具体版本号待补：winver 输出】
WebView2 Runtime: Edge 158+【待补：edge://version 的 WebView2 行】
复现插件: suhaoran.api-search 0.1.2（使用 [[contributes.dialogs]] 的任意插件应同样受影响）
```

### 复现步骤

1. 安装任意使用 `[[contributes.dialogs]]`（plugins/README.md：modal, resizable IDE dialog）的插件，例如 suhaoran.api-search 0.1.2；
2. 触发插件命令（api-search 为 `Meta+/`）打开插件 web dialog；
3. dialog 正常渲染，但**输入框收不到键盘事件**：直接打字无任何反应；
4. 用鼠标**点击一次输入框**（任意页面点击亦可）之后，键盘输入完全恢复正常，后续无异常。

同一插件在 macOS（WKWebView）上从不复现：dialog 打开即可输入，无需点击。

### 期望行为

dialog 打开后（或宿主主动 focus 输入框后）键盘即可用，与其他平台一致。

### 实际行为

Windows 上必须先发生一次真实点击（user activation）键盘才可用；程序化 focus（`iframe.focus()` + 输入框 `focus()`，含多重定时器重试）全部无效。

### 独立复现（市场同类插件，非本作者插件）

为排除插件自身因素，实测了市场上其他使用 `[[contributes.dialogs]]` 的插件，**同样复现**：

| 插件 | dialog | 结果 |
|---|---|---|
| fidelee.maven-search 1.0.9 | 920×630 搜索框（`web/index.html` input `autofocus`） | ❌ 同样失效：弹出后键盘不可用 |
| mlqk.api-endpoints 0.1.2 | 760×430（`web/dialog.html`） | ❌ 同样失效 |

这些插件的 web 侧都没有任何焦点特化处理（仅 `autofocus` + 单次 `.focus()`），即插件作者群体的普遍做法也无法规避——说明缺陷在宿主 web dialog 通道本身，任何依赖 `contributes.dialogs` 的插件都会命中。

### 已做排查（插件侧证据，供参考）

- 插件页面内已尝试：`window.focus()` → `iframe.focus()` → `input.focus()`，`setTimeout [0,60,200,500]ms` 多轮重试，`focusin` 事件确认 focus 到位——**键盘事件仍然不到达 iframe 文档**。说明问题不在页面 focus 链，而在 WebView 控件本身没有拿到系统键盘焦点；
- 排除了插件自身问题：同一 web dialog 在 macOS 全程正常；受影响范围与 `contributes.dialogs` 通道绑定（原生 `host::pick` 弹窗在 Windows 上无此问题，键盘由宿主原生处理）；
- 怀疑链与外部已知问题高度吻合：
  - **WebView2Feedback [#5157](https://github.com/MicrosoftEdge/WebView2Feedback/issues/5157)**：内容点击前收不到键盘事件，程序化 focus 无效，需真实点击；
  - **wry [#1755](https://github.com/tauri-apps/wry/pull/1755)**：Tauri 多 webview（child webview）路径下窗口重新激活后键盘死掉、点击后恢复；
  - **wry [#1924](https://github.com/tauri-apps/wry/pull/1924)**：`WM_SETFOCUS` 中同步 `MoveFocus` 会破坏 IME/TSF（候选框飞左上角、键盘失效）；
  - **Chromium 158（2026-11-17 起 WebView2 Runtime 自动跟随 Edge 158+）的 focus-without-user-activation 政策**：iframe 中程序化 focus 被限制，需要 user activation 或显式焦点委托。时间线与反馈吻合：本问题在 OpenIDEA 0.1.57→0.1.62 期间持续存在，正好覆盖 WebView2 升级到 158 的窗口。

### 相关上游 issue（同一 WebView2 通道的其他 Windows 异常，供交叉参考）

- #9383 WebView2卡死（报告环境 WebView2 158.0.4370.61 / Chromium 158）
- #11210 Windows: opening a new project window fails with WebView2 RPC_E_DISCONNECTED

### 建议修复方向（供维护者参考）

1. dialog `reveal` 流程最后一步由宿主对 WebView2 控件显式 `MoveFocus`（异步、在 `WM_SETFOCUS` 之后执行，避免 #1924 的 IME 时序问题），确保键盘焦点落在 webview；
2. dialog 的 web 页面 iframe 增加 `allow="autofocus"`，配合 WebKit/Chromium 两边的焦点委托语义；
3. 升级 wry/tauri 到包含 #1755 / #1924 修复的版本；
4. 兜底：Windows 下宿主在 dialog 打开后检测键盘焦点状态，未落位时提示「点击任意处开始输入」。

### 影响

所有使用 `contributes.dialogs` 的插件在 Windows 上首屏不可键入，需多一次点击；对 api-search 这类以输入为核心交互的插件（搜索 API）影响明显。插件侧已尽最大规避（focus 重试链、点击引导），根治只能在宿主层。市场多个第三方插件（见上文独立复现）已可证明这是宿主级通道缺陷，任何 dialogs 插件都无法幸免。

---

## 提交前待补信息清单

- [ ] `winver` 输出的具体 Windows 版本
- [ ] `edge://version` 中 WebView2 Runtime 版本号（验证是否 158+）
- [ ] 可选：一个最小复现插件（仅一个 `[[contributes.dialogs]]` + 一个 input），或指向 suhaoran.api-search 0.1.2 发布包
- [ ] Windows 录屏：打开 dialog → 打字无效 → 点击 → 输入正常
