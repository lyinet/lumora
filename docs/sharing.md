# Share links

In Quick Access or Capture History, click the link icon on a finished capture. Choose **Private link** (initial selection) or **Public link**, then 1 hour or 7 days (initial selection). **Copy Link** creates a separate local copy and places only its `file://` URL on the clipboard. No account, server or Internet upload is involved.

## Audit of the current paths

Lumora currently exports to the local filesystem or clipboard.

- `apps/lumora/src/capture_flow.rs` writes PNG captures and copies them to the pasteboard.
- `apps/lumora/src/doc_flow.rs` writes the editable `.lumora` document beside a capture.
- `apps/lumora/src/tutorial_flow.rs` writes Markdown and HTML tutorial exports or copies Markdown.
- `apps/lumora/src/transcribe_flow.rs` writes SRT and WebVTT files or copies chapters and summaries.
- `apps/lumora/src/clip_flow.rs` and `apps/lumora/src/subtitle_flow.rs` create trimmed, GIF, and subtitled recording files in background jobs.
- `crates/lumora-core/src/lumora_doc.rs` and `crates/lumora-core/src/tutorial/export.rs` own portable serialization and export formatting.

The action accepts exported PNG, JPEG, GIF, MP4 and MOV files. Wait for export to finish. Review the saved result first. Editable documents, originals embedded in them and sidecars are excluded. A link points to a snapshot. Changing or deleting the source leaves that copy in place.

## Core contract

`lumora_core::share` contains the following pieces.

- `ShareSource` describes a local path, download name, and content type. `from_path` infers common PNG, image, video, HTML, Markdown, subtitle, and JSON types.
- `ShareOptions` carries the privacy switch and an optional lifetime in seconds. The default is a public link with the privacy switch off, expiring after seven days. `None` means no expiry and should be exposed as an explicit user choice.
- `ShareLink` records an opaque id, URL, object key, privacy, creation time, and expiry. `is_expired` uses an injected timestamp in tests.
- `ShareAdapter` has `publish` and idempotent `revoke` methods. It does not expose credentials.
- `S3CompatibleStore` is the lower-level BYO transport contract. A future S3 or R2 client supplies `put_file`, `delete_object`, and `share_url` while keeping credentials, signing, HTTP, service-specific error classification, and endpoint configuration outside `lumora-core`.
- `S3CompatibleShareAdapter` adds a namespaced object key and translates `ShareOptions` into object metadata and a URL request. If URL creation fails after upload, it attempts to delete the new object.

A private S3/R2 link must be signed or protected by an equivalent gateway. A public link relies on the configured bucket or gateway policy. Lumora never changes bucket ACLs. For a public object with a finite lifetime, the store or gateway must enforce the expiry with a signed URL, lifecycle rule, or request-time policy.

Revocation deletes the object. This invalidates future reads and normally invalidates already-issued URLs once the object store observes the delete. It cannot recall a copy that another person already downloaded.

## Multipart uploads and retries

A store opts in by returning `Some(self)` from `S3CompatibleStore::multipart` and implementing `MultipartStore`. The default is a whole-file PUT. With multipart enabled, files up to 8 MiB still use one PUT. Larger files use one 8 MiB buffer, in order, with a limit of 10,000 parts checked before starting. Keep the export unchanged until publication returns. A length check catches resizing, but cannot detect all in-place edits.

`begin_multipart` receives the object key, metadata and file length. The returned `MultipartUpload` owns the session and ordered receipts. Each retry replaces the same one-based part number using the buffered bytes. A failed read, part or completion triggers one best-effort abort. URL creation runs only after completion. A URL failure triggers deletion of the completed object. If a completion response is lost, the transport must reconcile the remote state.

Each file or part PUT gets up to three attempts. The default `retry_delay` accepts timeout, connection reset, connection aborted and broken pipe errors, waiting 50 then 100 ms. Override it to classify transport errors or return `None` to avoid stacking retries. Keep this synchronous work off the UI thread. Begin, complete, abort and URL creation run at most once. See [multipart benchmark AR](performance.md#multipart-uploads-second-pass--分享分片第二轮--分享分段第二輪), [third-pass benchmark AZ](performance.md#multipart-uploads-third-pass--分享分片第三轮--分享分段第三輪) and [short benchmark T](performance.md#share-upload-retries--分享上传重试--分享上傳重試).

## Local adapter

`LocalFileShareAdapter` copies one source into a new directory under the configured root.

```text
<root>/<opaque-id>/payload
<root>/<opaque-id>/share.json
```

The manifest keeps the link and download metadata so the test hook can verify the same policy later. IDs use 128 bits from Unix `/dev/urandom`; publishing fails when a secure random source is unavailable. `open_at` rejects an expired or mismatched link. `purge_expired` removes expired local directories. `revoke` removes the directory and is safe to call again.

Private payloads use mode `0600` and public payloads use mode `0644` on Unix. The local URL is a `file://` URL. This adapter does not run a web server and does not use a cloud account.

The tests use a temporary source file and an in-memory `MockStore`. They cover private metadata, expiry at the boundary, Unix file modes, purge, idempotent revocation, upload policy forwarding, and invalid zero-second expiry.
## Access and cleanup

Use **Manage Local Links…** in the menu bar to copy again or revoke after restarting. Lumora stores copies under `~/Library/Application Support/Lumora/Shares`. Revocation removes the managed payload and manifest. If writing to the clipboard fails, the copy stays in the list for retry.

On this Mac, private copies use directory/file modes `0700/0600`. Public copies use `0755/0644`, so other users also need access through the parent folders. Both manifests use `0600`. A public file URL only works where the path is accessible. The app checks expiry before copying a link. A direct filesystem read can still work until removal. Lumora checks at launch and once per minute while running, scanning only when due. Sleep, quitting and filesystem errors can delay cleanup.

Both adapters accept `with_policy(SharePolicy)`. `require_private` rejects public links. `max_lifetime_secs` rejects longer or unlimited lifetimes before storage work. These publish limits leave existing links unchanged. The app caps new copies at seven days. The library retains its public seven-day default. `list` restores managed links from matching manifests. `validate_at` checks identity, expiry and read access without loading the payload. See [short measurements](performance.md#share-links--分享链接--分享連結).

The interface ships in English (default), Simplified Chinese and Traditional Chinese. Language settings persist. S3/R2 remains a transport interface for a future client.
