# 分享链接

本切片加入了与平台无关的分享适配层。后续应用流程可以用同一个入口把已经导出的本地文件变成链接，应用隐私策略，设置过期时间，并撤销对象。

## 现有路径审计

Lumora 目前只写入本地文件系统或剪贴板。

- `apps/lumora/src/capture_flow.rs` 写入 PNG 截图并复制到剪贴板。
- `apps/lumora/src/doc_flow.rs` 在截图旁写入可编辑的 `.lumora` 文档。
- `apps/lumora/src/tutorial_flow.rs` 写入 Markdown 和 HTML 教程，或复制 Markdown。
- `apps/lumora/src/transcribe_flow.rs` 写入 SRT 和 WebVTT，或复制章节和摘要。
- `apps/lumora/src/clip_flow.rs` 与 `apps/lumora/src/subtitle_flow.rs` 在后台生成剪辑、GIF 和带字幕的录屏文件。
- `crates/lumora-core/src/lumora_doc.rs` 与 `crates/lumora-core/src/tutorial/export.rs` 负责可移植的序列化和导出格式。

在本切片之前，项目没有上传、分享 URL、过期或撤销路径。适配器明确放在导出流程生成文件路径之后，不会改变截图、导出、剪贴板、历史记录或云端转写行为。

## 核心契约

`lumora_core::share` 包含以下部分。

- `ShareSource` 描述本地路径、下载文件名和内容类型。`from_path` 会识别常见的 PNG、图片、视频、HTML、Markdown、字幕和 JSON 类型。
- `ShareOptions` 携带隐私开关和可选的秒数期限。默认值是隐私开关关闭、七天后过期的公开链接。`None` 表示永不过期，界面应把它作为明确选择。
- `ShareLink` 记录不透明 ID、URL、对象键、隐私、创建时间和过期时间。测试可以传入时间检查 `is_expired`。
- `ShareAdapter` 提供 `publish` 和幂等的 `revoke`。它不暴露凭据。
- `S3CompatibleStore` 是自托管 BYO 传输契约。未来的 S3 或 R2 客户端提供 `put_file`、`delete_object` 和 `share_url`，凭据、签名、HTTP、服务错误分类与端点配置留在 `lumora-core` 之外。
- `S3CompatibleShareAdapter` 增加带命名空间的对象键，并把 `ShareOptions` 转成对象元数据和 URL 请求。上传完成后生成 URL 失败时，它会尝试删除刚上传的对象。

私密 S3/R2 链接必须使用签名 URL 或等效的网关保护。公开链接依赖已配置的存储桶或网关策略。Lumora 不会修改存储桶 ACL。公开对象如果设置了期限，存储层或网关必须用签名 URL、生命周期规则或请求时策略执行过期。

撤销会删除对象。对象存储看到删除后，后续读取会失败，通常已发出的 URL 也会失效。已经被其他人下载的副本无法召回。

## 分片上传与重试

存储实现 `MultipartStore` 并从 `S3CompatibleStore::multipart` 返回 `Some(self)` 即可开启分片。默认走整文件 PUT。开启后，8 MiB 及以下文件仍走单次 PUT，更大的文件按顺序复用一个 8 MiB 缓冲区，开始前检查 10,000 片上限。发布返回前请保持导出文件不变。长度检查可以发现大小变化，无法识别所有原地改写。

`begin_multipart` 接收对象键、元数据与文件长度。返回的 `MultipartUpload` 管理上传会话和按序排列的回执。重试使用缓冲区内相同数据，覆盖同一片号，片号从 1 开始。读取、分片写入或合并失败时尝试中止一次。合并成功后才生成链接，生成失败时尝试删除已完成的对象。若合并响应丢失，传输层需核实远端状态。

整文件或每片 PUT 各自最多尝试三次。`retry_delay` 默认仅对超时、连接重置、连接中止和管道断开重试，依次等待 50、100 毫秒。存储可覆盖该方法分类传输错误，也可返回 `None` 避免重复重试。同步调用应放在界面线程之外。创建、合并、中止和生成链接各至多执行一次。见[短基准 T](performance.md#share-upload-retries--分享上传重试--分享上傳重試)。

## 本地适配器

`LocalFileShareAdapter` 会把一个源文件复制到配置根目录下的新目录。

```text
<root>/<opaque-id>/payload
<root>/<opaque-id>/share.json
```

清单保存链接和下载元数据，因此测试钩子可以在读取时再次验证策略。ID 使用 Unix `/dev/urandom` 生成 128 位随机值，安全随机源不可用时发布会失败。`open_at` 会拒绝过期或不匹配的链接。`purge_expired` 会删除已过期的本地目录。`revoke` 会删除目录，重复调用也安全。

在 Unix 上，私密载荷使用 `0600`，公开载荷使用 `0644`。本地 URL 是 `file://` URL。这个适配器不会运行 Web 服务器，也不会使用云账号。

测试使用临时源文件和内存中的 `MockStore`。覆盖私密元数据、过期边界、Unix 文件权限、清理、幂等撤销、上传策略转发，以及零秒过期的拒绝。

## 界面文案与语言

`lumora_core::i18n::Msg` 中的分享 key 已提供英文、简体中文和繁体中文。新安装仍通过 `LanguagePref::English` 默认使用英文。这些 key 已可供后续设置页或快速访问集成使用。本切片没有加入网络开关，也不会把存储凭据写入设置。

## 后续范围

下一切片可以把分享操作加入快速访问卡片和历史窗口。它应传入最终导出的文件，使用用户选择的 `ShareOptions`，只复制 `ShareLink.url`，并保留撤销所需的链接记录。具体的 S3/R2 客户端随后实现 `S3CompatibleStore`，无需改动截图或导出代码。
