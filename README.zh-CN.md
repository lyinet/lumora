<p align="center">
  <img src="assets/readme/cover-zh.jpg" width="100%" alt="Lumora，让每次捕捉都出彩。macOS 桌面上有一个 1120 × 700 的选区，带缩放控制点和像素放大镜。">
</p>

<p align="center">
  <a href="README.md">English</a> · <b>简体中文</b> &nbsp;|&nbsp;
  <a href="#功能">功能</a> ·
  <a href="#快捷键">快捷键</a> ·
  <a href="#安装">安装</a> ·
  <a href="#已知限制">已知限制</a> ·
  <a href="#架构">架构</a> ·
  <a href="#路线图">路线图</a>
</p>

**Lumora** 是一款适用于 **macOS 14+** 的原生菜单栏截图与录屏工具。按 <kbd>⌥</kbd> <kbd>⇧</kbd> <kbd>4</kbd> 截取区域，截好后可以直接拖进其他应用，也可以打开编辑器标注。

**早期 Alpha** · 最新预发布版为 [v0.7.0](CHANGELOG.md)。下文的[三语界面](#语言支持)、[新标注样式](#标注样式)和[发布检查](#发布检查)已合入当前源码。

## 功能

以下为使用示例内容绘制的界面示意图。编辑器和字幕窗口展示的是局部细节。

<table>
  <tr>
    <td width="50%" valign="top">
      <img src="assets/readme/feature-area.svg" width="100%" alt="蓝色高亮框和像素尺寸随指针悬停的窗口而变化。">
      <h3>区域与窗口截图</h3>
      <p>在冻结的画面上拖出选区，或单击高亮窗口。选区会吸附到窗口和屏幕边缘。用放大镜对准像素，按 <kbd>C</kbd> 拷贝十六进制色值。</p>
    </td>
    <td width="50%" valign="top">
      <img src="assets/readme/feature-quick-access.svg" width="100%" alt="从快速访问卡片堆栈中将截图拖进聊天窗口。">
      <h3>快速访问</h3>
      <p>悬停在截图上即可拷贝、保存、标注、钉图或删除，也可以将卡片拖入其他应用。左下角最多叠放三张卡片，默认六秒后隐藏。</p>
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <img src="assets/readme/feature-pin.svg" width="100%" alt="日落截图悬浮在代码窗口上方，大小和不透明度随滚动变化。">
      <h3>钉在屏幕上</h3>
      <p>将截图悬浮在窗口上方作为参考。拖动可移动，滚动可围绕指针缩放，按住 <kbd>⌥</kbd> 滚动可调节不透明度。双击或按 <kbd>Esc</kbd> 关闭。</p>
    </td>
    <td width="50%" valign="top">
      <img src="assets/readme/feature-recording.svg" width="100%" alt="红色虚线标出录制区域，倒计时结束后出现计时器和停止按钮。">
      <h3>屏幕录制</h3>
      <p>录制选区或整个屏幕，输出 H.264 或 HEVC 编码的 MP4，支持 30 或 60 fps。可录入系统音频、麦克风、点击涟漪和按键提示。录制控件不会出现在视频里。</p>
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <img src="assets/readme/feature-editor-zh.jpg" width="100%" alt="编辑器局部可见不透明度滑块，矩形的填充和线条分别勾选了半透明和虚线。">
      <h3>标注编辑器 · 当前源码</h3>
      <p>用箭头指向细节，用半透明矩形框选区域，或用荧光笔高亮文字。样式栏可以调节不透明度、填充、箭头和线型。</p>
    </td>
    <td width="50%" valign="top">
      <img src="assets/readme/feature-subtitles-zh.jpg" width="100%" alt="字幕窗口可见视频帧上的字幕、进度滑块及 SRT 和 VTT 导出按钮。">
      <h3>字幕与预览</h3>
      <p>在录屏卡片上点<b>字幕</b>。拖动进度滑块或点入某行转写文本即可预览修改。支持导出 SRT、WebVTT，也可将字幕烧录到视频副本。</p>
    </td>
  </tr>
</table>

### 标注样式

在当前源码构建的编辑器里，选中标注或选择绘图工具，点滑杆图标打开**样式与模板**菜单。菜单选项会随图形变化。

在**标注模板**中选择红色箭头、蓝色圆角框或黄色荧光笔。窄窗口可从 **…** 进入。套用模板会取消选中，为下一笔设置工具和样式，已有标注和撤销记录保持不变。

要跨截图复用样式，选中一条可调色的标注，或在未选中标注时配置绘图工具。在**个人模板**中点**保存新模板…**，输入不重复的名称，最多 32 个字符。点列表中的名称即可为下一笔套用工具和样式。裁剪时请先结束裁剪。

除三个内置模板外，还可保存 **8 个个人模板**。点**替换模板…**可用当前样式更新指定模板。点**重命名模板…**或**删除模板…**，再按名称选择要操作的模板。达到上限后，可以直接替换已有样式，或删除一个模板来腾出名额。

旧版的单个模板会自动显示为**我的模板**。首次成功修改后，Lumora 才会更新本地设置文件旁的 `annotation-template.json`。文件只保存名称、工具和外观，不包含原图、标注文字或坐标。

| 控件 | 效果 |
|---|---|
| 不透明度 | 滑块范围为 10% 到 100%。工具栏较窄时，在 **…** 中选择 100%、75%、50% 或 25%。打码始终保持不透明。 |
| 填充 | 矩形和椭圆可选无填充、实心或半透明。有填充时点图形内部即可选中。 |
| 箭头样式 | 可选无箭头、实心箭头、开口箭头或双向箭头。弯曲箭头的端点沿曲线切线方向绘制。 |
| 线条 | 直线、箭头、矩形和椭圆可选实线、虚线或点线。箭头端部保持连续。 |
| 荧光笔 | 高亮改用正片叠底混合，编辑和导出时底下的深色文字依然清晰。重新打开旧文档时也会采用新的混合方式。 |

每次样式调整都可以单步撤销。默认情况下，Lumora 在 PNG 旁保存可编辑的 `.lumora` 文档，内含原始截图、标注和美化设置。重新打开后可调整裁剪，或在**美化**面板修改背景、留白、圆角、阴影和宽高比。

> [!IMPORTANT]
> 当前编辑器可以读取 schema 1 文档，保存时使用 **schema 2** 来保留新样式。v0.7.0 及更早版本无法打开 schema 2 文档。需要交替使用新旧版本时，请先保留旧文档副本。

### 截图、搜索与打码

- **滚动截图**会跟随你的滚动操作。按 <kbd>⌥</kbd> <kbd>⇧</kbd> <kbd>S</kbd> 框选滚动内容，缓慢向上或向下滚动，按 <kbd>Enter</kbd> 完成。拼接时会识别固定的页眉、页脚和侧栏。
- **识别文字**使用 Mac 上的 Vision 识别并拷贝文字。可将表格还原为 Markdown 或 CSV、恢复代码缩进或生成清单。摘要和翻译需要开启 AI 写作。
- **智能打码**在本机检测人脸以及邮箱、电话、证件号码和凭据等敏感文字。在编辑器按 <kbd>⌘</kbd> <kbd>⇧</kbd> <kbd>R</kbd> 批量添加马赛克或模糊，可整组撤销。在**设置 → 截图**中选择检测类别和是否自动打码。分享前请检查结果。
- **截图历史**支持按文件名和截图文字搜索，并可重新打开对应的可编辑文档。保留期限可选 30 天或 90 天，将旧文件移到废纸篓前会请求确认。勾选**只搜文字**可检索 OCR 结果，点按**复制文字**或在聚焦图像后按 **⌘⇧C** 即可复制识别文字。
- **截图历史收藏**。点按文件名旁的星标即可**收藏**或**取消收藏**。勾选**只看收藏**可叠加当前类型、文件名和 OCR 搜索条件，也可配合**只搜文字**使用。编辑或重启后仍保留星标。收藏项目仍适用原有的保留期限和移到废纸篓操作。
- 在截图历史中多选项目后，可一次**收藏所选**或**取消所选收藏**。点按**导出 OCR Markdown…**可将所选项目的 OCR 文字合并为一个 Markdown 文件，没有 OCR 文字的项目会保留明确标记。原有的**导出…**仍会把截图和录屏复制到指定文件夹。
- **截图历史标签**。勾选一个或多个项目，输入标签名或选择已有标签，然后点按**添加标签**或**移除标签**。每次只更改所选项目的这一个标签。标签名区分大小写，可以包含空格。在**全部标签**菜单中选择标签，可与类型、**只看收藏**、文件名或 OCR 搜索叠加使用，也支持**只搜文字**。重新选择**全部标签**只会清除标签筛选。
- **[键盘与 VoiceOver](docs/history-keyboard.md#简体中文)** 支持在截图历史中按 **⌘F** 搜索，按 **⌘⇧F** 聚焦首个结果，再用方向键浏览、空格键勾选、回车键打开。
- **[批量导出](docs/export-queue.md#简体中文)** 将选中的截图和录屏复制到指定文件夹。可在菜单栏的导出队列中查看进度、取消剩余任务或重试失败项。

### 从录屏到教程

- 在菜单栏选择**暂停录制**会结束当前片段并停止采集。选择**继续录制…**，选取 `.lumorarec` 文件夹，再选择与原录屏像素尺寸相同的目标。编码器、系统音频和麦克风设置须与原录屏一致。停止时会合并为新的 MP4，暂停时间不计入成片。
- 暂停或异常退出后，可用**保存中断的录屏…**选取同一文件夹，保存可播放的片段，不会重新开启采集。异常退出可能损失未写完的尾段，首个分片尚未完成时可能没有可恢复的内容。点击日志在每段结束时写入。草稿位于输出目录，关闭保存到磁盘时改用临时目录，临时草稿沿用七天清理规则。原生恢复仍待 macOS 实机验证。
- **点击和按键提示**可以帮助观众跟随操作。按键提示默认关闭，开启后会按当前键盘布局显示快捷键和特殊键，跳过普通打字，并在安全输入期间隐藏。Lumora 在 `<movie>.events.json` 中记录点击时间、位置和应用，不记录按键。
- **生成教程**根据录屏和点击日志生成带高亮画面的可编辑步骤，可导出 Markdown 或独立的 HTML 页面。
- **剪辑 / GIF**使用在录屏卡片或历史记录中选定的时间范围。剪辑已保存的视频会生成副本，临时录屏会就地裁剪。点击时间和字幕同步平移，教程步骤不会保留。
- **转写**默认使用本机 Apple 语音识别。在**设置 → 录屏**中选择语言和音源。可查看摘要和章节，调整字幕字号、顶部或底部位置及背景框。修改保存在 `<movie>.transcript.json` 中。

### 本地优先

截图、标注、OCR 和基于规则的打码都在本机运行。**AI 写作**默认关闭。连接 OpenAI、DeepSeek 或本地 Ollama 等服务后，按 <kbd>⌘</kbd> <kbd>J</kbd> 可生成说明、替代文本、翻译或摘要。编辑器默认发送识别出的文字和标注文本，跳过已裁掉或打码的区域。只有主动开启图片发送选项才会发送截图。可选的 AI 打码复核会发送识别出的文字。

经你允许，Apple 语音识别可使用 Apple 服务器。选择兼容 Whisper 的云端接口会向服务商发送音频（上限 25 MB）。分享打码后的截图时，请检查并发送导出的 PNG。可编辑文档中保留了原图。

## 语言支持

全新安装当前版本时默认使用**英文**。在 **Settings → General → Language（设置 → 通用 → 语言）** 中可选择 **English**、**简体中文**、**繁體中文** 或 **System Default（跟随系统）**。已有选择会保留。跟随系统时按 macOS 偏好顺序匹配首个支持的语言，包括简体中文 `zh-Hans` / `zh-CN` 和繁体中文 `zh-Hant` / `zh-TW` / `zh-HK` / `zh-MO`。v0.7.0 预发布版默认跟随系统。

## 快捷键

使用 Option-Shift 组合，避免与 macOS 自带的 <kbd>⇧</kbd><kbd>⌘</kbd><kbd>3</kbd>/<kbd>4</kbd>/<kbd>5</kbd> 冲突。所有快捷键都可在 **设置 → 快捷键** 中重新绑定。

| 全局 | 快捷键 |
|---|---|
| 区域截图 | <kbd>⌥</kbd> <kbd>⇧</kbd> <kbd>4</kbd> |
| 全屏截图 | <kbd>⌥</kbd> <kbd>⇧</kbd> <kbd>3</kbd> |
| 窗口截图 | <kbd>⌥</kbd> <kbd>⇧</kbd> <kbd>5</kbd> |
| 识别文字 (OCR) | <kbd>⌥</kbd> <kbd>⇧</kbd> <kbd>2</kbd> |
| 录屏（开始 / 停止） | <kbd>⌥</kbd> <kbd>⇧</kbd> <kbd>R</kbd> |
| 打开截图文件夹 | <kbd>⌥</kbd> <kbd>⇧</kbd> <kbd>O</kbd> |
| 截图历史 | <kbd>⌥</kbd> <kbd>⇧</kbd> <kbd>H</kbd> |
| 滚动截图（开始 / 完成） | <kbd>⌥</kbd> <kbd>⇧</kbd> <kbd>S</kbd> |

| 截图界面内 | 按键 |
|---|---|
| 拖动时移动整个选区 | <kbd>Space</kbd> |
| 锁定宽高比 | <kbd>⇧</kbd> |
| 微调 1 pt · 10 pt · 调整大小 | <kbd>←</kbd> <kbd>↑</kbd> <kbd>→</kbd> <kbd>↓</kbd> · 加 <kbd>⇧</kbd> · 加 <kbd>⌥</kbd> |
| 临时关闭边缘吸附 | 拖动时按住 <kbd>⌥</kbd> |
| 拷贝放大镜下的颜色（十六进制） | <kbd>C</kbd> |
| 确认（或双击） | <kbd>Enter</kbd> |
| 取消 | <kbd>Esc</kbd> |

## 安装

**要使用最新功能，请从当前源码构建。** 体验 v0.7.0 预发布版可在 Releases 中查找 `Lumora-0.7.0.dmg`，将 Lumora 拖到“应用程序”，再从访达打开。该版本采用 ad-hoc 签名。若需重新授权，请看[故障排除](#故障排除)。

**Homebrew cask 仍是草案。** [模板](packaging/homebrew/lumora.rb)中的校验值是占位符。发布前需要先取得签名并公证过的 DMG，再填入它的真实 SHA-256。

### 从源码构建

请使用 macOS 14 或更高版本，安装 Xcode 命令行工具和稳定版 Rust（工作区最低要求为 1.80）。在仓库根目录任选一种方式运行。

```sh
# 在终端运行调试版本
cargo run -p lumora

# 或构建适用于 Apple Silicon 和 Intel 的通用应用与 DMG
scripts/bundle.sh
```

在未打标签的提交上，本地打包默认使用 ad-hoc 签名。从访达打开 `dist/Lumora.app`，让权限授予应用本身。本地 Developer ID 签名与公证步骤见[签名指南](docs/signing.md)。

### 发布检查

- [CI 工作流](.github/workflows/ci.yml)在 Linux 和 macOS 上跑测试，在 macOS 上检查格式、运行 Clippy 并打包通用应用。工作流将 Actions 固定到提交 SHA，仓库权限只读。工作流和 Shell 脚本检查、依赖审计及 `lumora-core` 覆盖率详见 [English](docs/ci.md)、[简体中文](docs/ci.zh-CN.md)和[繁體中文](docs/ci.zh-TW.md)文档。
- 分支和拉取请求构建可回退到 ad-hoc 签名。`v*` 标签构建在打包前运行[发布预检](scripts/release-preflight.sh)，必须提供完整的 Developer ID 签名凭据和一套完整的公证凭据。凭据缺失或公证失败都会阻止标签构建通过。工作流上传 DMG 构建产物，正式发布需要单独操作。详见[签名指南](docs/signing.md)。

快速访问和截图历史支持拷贝本地文件链接，可选择私密或公开、1 小时或 7 天。可通过“管理本地链接”重新拷贝或撤销。实际清理前仍可直接访问文件。详见[英文](docs/sharing.md)、[简体中文](docs/sharing.zh-CN.md)和[繁體中文](docs/sharing.zh-TW.md)。

### 权限

手动启动时，如果还没有屏幕录制权限，Lumora 会先说明用途。选**请求权限**才会向 macOS 申请，选**以后再说**可以继续使用已保存的文件。从菜单栏的 **Lumora → 屏幕录制权限…** 可重新打开[权限引导](docs/onboarding.md#简体中文)。登录自启时不会弹出引导。

| 权限 | 用途 |
|---|---|
| **屏幕录制** | 所有截图与录屏（必需） |
| **麦克风** | 录下你的声音，仅在“设置 → 录屏”中开启麦克风时 |
| **语音识别** | 请求生成字幕时使用 Apple 语音识别转写录屏 |
| **输入监控** | 录屏时的按键提示，仅在“设置 → 录屏”中开启时（只监听，不保存任何内容） |
| **钥匙串** | 保存和读取 AI 服务商的 API 密钥（`app.lumora.ai`），仅在使用 AI 功能时 |

滚动截图无需“辅助功能”或“输入监控”权限。

## 已知限制

- **真机测试仍在进行。** 早期在 Mac mini M4 上发现的一些问题已在 v0.6.1–v0.6.3 修复。滚轮驱动的长图拼接、录屏期间切换键盘布局、字幕实时预览和签名发布流程仍需在真机上验证。详见[硬件验证清单](STATUS.md)。
- **显示器与滚动截图。** 截图可跨屏，跨屏录制只保留一块显示器内的画面。长图高度达到 20,000 像素，或开始滚动后连续 12 帧无法对齐时，滚动截图会停止并保留已拼接的部分。
- **转写。** 本机语音识别取决于所选语言是否可用。纯音频录制没有视频帧可供预览。
- **ad-hoc 构建。** 更新后，macOS 可能再次请求录屏、麦克风等权限及钥匙串访问授权。

### 故障排除

**找不到主窗口。** Lumora 常驻菜单栏。从访达或聚焦搜索再次打开即可显示设置。若在 macOS 26 上看不到图标，请检查**系统设置 → 菜单栏**。

**截图没有反应。** 从访达打开 `/Applications` 中的应用。从终端运行二进制文件可能会把屏幕录制权限授予终端。在**系统设置 → 隐私与安全性 → 屏幕与系统音频录制**中视情况移除旧条目，再重新授权并启动应用。如需单独重置 Lumora 的录屏权限，可运行 `tccutil reset ScreenCapture com.lumora.app`。

**滚动截图提前停止。** 将指针留在滚动区域内，降低滚动速度。在 `~/Library/Logs/Lumora/lumora.log` 中查找 `scrolling capture summary` 和 `scrolling capture frames`。设置 `LUMORA_DEBUG=1` 可记录详情。分享日志片段前请移除隐私信息。

<details>
<summary><b>在 Linux 或 CI 中开发</b></summary>

<br>

运行与 Linux CI 任务相同的跨平台测试。

```sh
cargo test --locked -p lumora-core -p lumora-ui -p lumora-capture -p lumora-ai
```

安装 Apple 目标后，也可以在其他主机上对应用做类型检查。

```sh
rustup target add aarch64-apple-darwin x86_64-apple-darwin
cargo check --workspace --target aarch64-apple-darwin
cargo clippy --workspace --all-targets --target x86_64-apple-darwin -- -D warnings
```

</details>

<details>
<summary><b>设置与日志</b></summary>

<br>

设置以 TOML 格式保存在 `~/Library/Application Support/Lumora/settings.toml`。缺失的键使用默认值，未知的键会被忽略，损坏的文件会被移到 `settings.toml.bak`。清除的快捷键会保存为 `""`，重启后依然保持清除状态。

截图历史索引（`history.json`）包括文件名、尺寸、OCR 文字、收藏状态和标签。索引及缩略图缓存 `Thumbnails/` 与设置文件保存在同一目录。编辑、重新扫描或重启后仍保留标签。重新扫描可以重建文件列表和缩略图，删除索引会丢失收藏状态和标签。日志位置和调试方法见[故障排除](#故障排除)。

</details>

## 架构

<p align="center">
  <img src="assets/readme/architecture.svg" width="720" alt="五个 crate，依赖方向自上而下：最上层是 apps/lumora，其下是 lumora-ui、lumora-ai 与 lumora-capture，它们都依赖 lumora-core">
</p>

Lumora 使用 Rust，通过类型化的 `objc2` 绑定调用 AppKit、Core Animation 和 ScreenCaptureKit。选区、弹簧动效和文档逻辑独立于 macOS。

| Crate | 职责 |
|---|---|
| [`apps/lumora`](apps/lumora) | 可执行程序：`NSApplication`、状态栏图标、隐藏的主菜单、Carbon 全局快捷键、应用状态，以及截图 / 录屏 / 文字识别 / 打码 / 教程 / 转写流程 |
| [`lumora-ui`](crates/lumora-ui) | AppKit + Core Animation：截图界面、快速访问、钉图、快门、倒计时、录屏控件、设置、引导、标注编辑器 + 美化面板 + AI 结果面板、识别文字操作面板、点击涟漪浮层、教程、字幕与截图历史窗口 |
| [`lumora-ai`](crates/lumora-ai) | OpenAI 兼容的流式对话与 `/audio/transcriptions` 客户端、钥匙串密钥存储 |
| [`lumora-capture`](crates/lumora-capture) | ScreenCaptureKit、ImageIO、AVFoundation（含 macOS 14 上的 `AVCaptureSession` 麦克风）、剪贴板、美化渲染、Vision 文字识别与人脸检测、教程帧渲染、Apple 语音转写 |
| [`lumora-core`](crates/lumora-core) | 纯 Rust：几何、弹簧、选区状态机、吸附、设置、文件名、快捷键解析、布局、录屏状态机、美化模型、`.lumora` 文档格式、AI 设置/提示词/流式解析、打码检测器、表格 / 代码提取、点击记录、教程模型与导出、字幕（SRT / VTT、章节、摘要、烧录排版）、临时文件夹清理、截图历史索引、分享适配器契约与本地文件生命周期 |

深入了解：[ARCHITECTURE.md](ARCHITECTURE.md)（线程模型、数据流、坐标空间）· [DESIGN.md](DESIGN.md)（颜色、形状、字体与动效令牌）。

## 路线图

| 阶段 | 进展 |
|---|---|
| v0.7.0 预发布版 | 滚轮驱动的滚动截图、适配键盘布局的按键提示、字幕烧录实时预览。 |
| 当前源码 | 默认英文，支持简体和繁体中文，新增标注样式、schema 2、更严格的 CI 与发布标签检查。 |
| 下一步 | 在 Apple Silicon 和 Intel 上测试，覆盖 macOS 14 和 15。在真机上验证经 Developer ID 签名及公证的构建。 |
| 后续计划 | Homebrew 分发、Sparkle 更新、摄像头浮窗及快捷指令集成。 |

- [x] **v0.1 —— 截图与录屏：** 在冻结画面上的区域/窗口/全屏截图、快速访问、钉图、屏幕录制、设置、引导
- [x] **v0.2 —— 标注：** 标注编辑器、OCR（截取文字）、提示浮窗、简体中文本地化、应用图标、仅窗口模式、跨显示器选区
- [x] **v0.3 —— 美化：** 背景、留白、阴影、窗口边框、固定比例；可再编辑的 `.lumora` 文档
- [x] **v0.4 —— AI 写作：** 使用你自己的服务商生成说明、步骤指南、替代文本，以及润色、翻译、总结
- [x] **v0.5 —— AI 组合：** 智能打码（本机检测、一键马赛克 / 模糊、可选 AI 检查）；文字识别操作面板与截图转表格 / 代码，本地优先；点击涟漪、点击事件记录与 macOS 14 麦克风录制；录屏转分步教程；字幕、摘要与章节（本机或云端识别，导出 SRT / VTT）
- [x] **v0.5.1 —— 打磨：** 剪贴板改用 PNG；每张截图只识别一次文字（AI 写作不再读取已裁掉或已打码的文字）；钥匙串读取不再阻塞主线程；字幕窗口更稳健；字幕错误提示更清晰；设置各标签页可滚动

- [x] **v0.6 —— 历史与录屏增强：** 截图历史窗口（<kbd>⌥</kbd><kbd>⇧</kbd><kbd>H</kbd>）、按键提示、剪辑与导出 GIF、字幕烧录、滚动截图（<kbd>⌥</kbd><kbd>⇧</kbd><kbd>S</kbd>）

- [x] **v0.7.0 —— 滚动、按键与字幕：** 由滚轮驱动的滚动截图、按键提示适配键盘布局、字幕烧录实时预览（等待真机验证）

**v0.7 —— 下一步**

- [ ] 在 Apple Silicon 与 Intel（macOS 14 和 15）上真机调试并修复问题
- [ ] 在 CI 中进行 Developer ID 签名与公证——流程已就绪（[docs/signing.md](docs/signing.md)），等待 Apple 开发者账号

**以后**

- [ ] Sparkle 自动更新、Homebrew cask
- [ ] 编辑器打磨、录屏恢复实机测试与摄像头气泡、云端分享链接、快捷指令自动化
- [ ] Mac App Store 版本、更多语言（日、德、法、西）

完整内容见 [ROADMAP.md](ROADMAP.md) 和 [CHANGELOG.md](CHANGELOG.md)。
当前真机验证记录见[测试状态](STATUS.md)。

## 参与贡献

欢迎在 Mac 上试用 Lumora。遇到问题时，请在 issue 中写明芯片型号、macOS 版本、构建版本或标签，以及复现步骤。

- 较大改动请先开 issue 讨论。
- 在 Mac 上运行 `cargo fmt --all -- --check`、`cargo clippy --locked --workspace --all-targets -- -D warnings` 和 `cargo test --locked --workspace`。
- 同步更新 `crates/lumora-ui/src/tokens.rs` 和 [DESIGN.md](DESIGN.md)。
- 仅在 FFI 调用中使用 unsafe 代码，每个代码块都要写明 `SAFETY:` 注释。

### 重新生成 README 图片

安装 Pillow、NumPy、Noto Sans Display 和 Noto Sans CJK 后，运行 `python3 scripts/render_readme.py`。[渲染脚本](scripts/render_readme.py)列出了测试版本，支持用 `--fonts DIR` 指定字体目录。脚本可离线重建双语封面、编辑器和字幕示意图，以及[中英预览拼图](assets/readme/cover-preview.jpg)。另有四张独立的 SVG 动图。

## 许可证

[MIT](LICENSE) © lyinet
