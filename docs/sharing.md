# Share links

This slice adds the platform-independent share adapter layer. It gives a future app flow one place to turn an already-exported local file into a link, apply a privacy policy, set an expiry, and revoke the object.

## Audit of the current paths

Lumora currently exports to the local filesystem or clipboard.

- `apps/lumora/src/capture_flow.rs` writes PNG captures and copies them to the pasteboard.
- `apps/lumora/src/doc_flow.rs` writes the editable `.lumora` document beside a capture.
- `apps/lumora/src/tutorial_flow.rs` writes Markdown and HTML tutorial exports or copies Markdown.
- `apps/lumora/src/transcribe_flow.rs` writes SRT and WebVTT files or copies chapters and summaries.
- `apps/lumora/src/clip_flow.rs` and `apps/lumora/src/subtitle_flow.rs` create trimmed, GIF, and subtitled recording files in background jobs.
- `crates/lumora-core/src/lumora_doc.rs` and `crates/lumora-core/src/tutorial/export.rs` own portable serialization and export formatting.

There was no upload, share URL, expiry, or revocation path before this slice. The adapter is intentionally called after one of these flows has produced a file path. It does not change capture, export, clipboard, history, or cloud transcription behavior.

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

Each file or part PUT gets up to three attempts. The default `retry_delay` accepts timeout, connection reset, connection aborted and broken pipe errors, waiting 50 then 100 ms. Override it to classify transport errors or return `None` to avoid stacking retries. Keep this synchronous work off the UI thread. Begin, complete, abort and URL creation run at most once. See [short benchmark T](performance.md#share-upload-retries--分享上传重试--分享上傳重試).

## Local adapter

`LocalFileShareAdapter` copies one source into a new directory under the configured root.

```text
<root>/<opaque-id>/payload
<root>/<opaque-id>/share.json
```

The manifest keeps the link and download metadata so the test hook can verify the same policy later. IDs use 128 bits from Unix `/dev/urandom`; publishing fails when a secure random source is unavailable. `open_at` rejects an expired or mismatched link. `purge_expired` removes expired local directories. `revoke` removes the directory and is safe to call again.

Private payloads use mode `0600` and public payloads use mode `0644` on Unix. The local URL is a `file://` URL. This adapter does not run a web server and does not use a cloud account.

The tests use a temporary source file and an in-memory `MockStore`. They cover private metadata, expiry at the boundary, Unix file modes, purge, idempotent revocation, upload policy forwarding, and invalid zero-second expiry.

## UI copy and language

The share keys in `lumora_core::i18n::Msg` are complete in English, Simplified Chinese, and Traditional Chinese. New installations continue to default to English through `LanguagePref::English`. The keys are ready for a later Settings or Quick Access integration. This slice does not add a network toggle or store credentials to settings.

## Deliberate follow-up

The next app slice can add a share action to Quick Access and history. It should pass the final exported file, use the selected `ShareOptions`, copy only `ShareLink.url`, and retain the link record needed for revoke. A concrete S3/R2 client can then implement `S3CompatibleStore` without changing capture or export code.
