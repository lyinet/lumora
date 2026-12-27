# 分享連結

本切片加入了與平台無關的分享適配層。後續應用程式流程可以用同一個入口，把已經匯出的本機檔案變成連結，套用隱私策略，設定到期時間，並撤銷物件。

## 現有路徑稽核

Lumora 目前只寫入本機檔案系統或剪貼簿。

- `apps/lumora/src/capture_flow.rs` 寫入 PNG 截圖並複製到剪貼簿。
- `apps/lumora/src/doc_flow.rs` 在截圖旁寫入可編輯的 `.lumora` 文件。
- `apps/lumora/src/tutorial_flow.rs` 寫入 Markdown 和 HTML 教學，或複製 Markdown。
- `apps/lumora/src/transcribe_flow.rs` 寫入 SRT 和 WebVTT，或複製章節和摘要。
- `apps/lumora/src/clip_flow.rs` 與 `apps/lumora/src/subtitle_flow.rs` 在背景產生剪輯、GIF 和含字幕的錄影檔案。
- `crates/lumora-core/src/lumora_doc.rs` 與 `crates/lumora-core/src/tutorial/export.rs` 負責可移植的序列化和匯出格式。

在本切片之前，專案沒有上傳、分享 URL、到期或撤銷路徑。適配器放在匯出流程產生檔案路徑之後，不會改變截圖、匯出、剪貼簿、歷史記錄或雲端轉錄行為。

## 核心契約

`lumora_core::share` 包含以下部分。

- `ShareSource` 描述本機路徑、下載檔名和內容類型。`from_path` 會辨識常見的 PNG、圖片、影片、HTML、Markdown、字幕和 JSON 類型。
- `ShareOptions` 攜帶隱私開關和可選的秒數期限。預設是隱私開關關閉、七天後到期的公開連結。`None` 表示永不到期，介面應把它作為明確選擇。
- `ShareLink` 記錄不透明 ID、URL、物件鍵、隱私、建立時間和到期時間。測試可以傳入時間檢查 `is_expired`。
- `ShareAdapter` 提供 `publish` 和具冪等性的 `revoke`。它不暴露憑據。
- `S3CompatibleStore` 是自託管 BYO 傳輸契約。未來的 S3 或 R2 客戶端提供 `put_file`、`delete_object` 和 `share_url`，憑據、簽名、HTTP、服務錯誤分類與端點設定留在 `lumora-core` 之外。
- `S3CompatibleShareAdapter` 增加帶命名空間的物件鍵，並把 `ShareOptions` 轉成物件元資料和 URL 請求。上傳完成後產生 URL 失敗時，它會嘗試刪除剛上傳的物件。

私密 S3/R2 連結必須使用簽名 URL 或等效的閘道保護。公開連結依賴已設定的儲存貯體或閘道策略。Lumora 不會修改儲存貯體 ACL。公開物件如果設定了期限，儲存層或閘道必須用簽名 URL、生命週期規則或請求時策略執行到期。

撤銷會刪除物件。物件儲存服務看到刪除後，後續讀取會失敗，通常已發出的 URL 也會失效。已經被其他人下載的副本無法召回。

## 分段上傳與重試

儲存服務實作 `MultipartStore` 並從 `S3CompatibleStore::multipart` 回傳 `Some(self)` 即可啟用分段。預設走整檔 PUT。啟用後，8 MiB 以下（含）的檔案仍走單次 PUT，較大的檔案依序重用一個 8 MiB 緩衝區，開始前檢查 10,000 段上限。發佈完成前請保持匯出檔案不變。長度檢查可發現大小變化，無法辨識所有原地改寫。

`begin_multipart` 接收物件鍵、中繼資料與檔案長度。回傳的 `MultipartUpload` 管理上傳工作階段與依序排列的回執。重試使用緩衝區內相同資料，覆寫同一段號，段號從 1 開始。讀取、分段寫入或合併失敗時嘗試中止一次。合併成功後才產生連結，產生失敗時嘗試刪除已完成的物件。若合併回應遺失，傳輸層需核實遠端狀態。

整檔或每段 PUT 各自最多嘗試三次。`retry_delay` 預設僅對逾時、連線重設、連線中止與管道中斷重試，依序等待 50、100 毫秒。儲存服務可覆寫該方法分類傳輸錯誤，也可回傳 `None` 避免重複重試。同步呼叫應放在介面執行緒之外。建立、合併、中止與產生連結各至多執行一次。見[短基準 T](performance.md#share-upload-retries--分享上传重试--分享上傳重試)。

## 本機適配器

`LocalFileShareAdapter` 會把一個來源檔案複製到設定根目錄下的新目錄。

```text
<root>/<opaque-id>/payload
<root>/<opaque-id>/share.json
```

清單保存連結和下載元資料，因此測試鉤子可以在讀取時再次驗證策略。ID 使用 Unix `/dev/urandom` 產生 128 位元隨機值，安全隨機來源不可用時發佈會失敗。`open_at` 會拒絕已到期或不相符的連結。`purge_expired` 會刪除已到期的本機目錄。`revoke` 會刪除目錄，重複呼叫也安全。

在 Unix 上，私密載荷使用 `0600`，公開載荷使用 `0644`。本機 URL 是 `file://` URL。這個適配器不會執行 Web 伺服器，也不會使用雲端帳號。

測試使用暫存來源檔案和記憶體中的 `MockStore`。覆蓋私密元資料、到期邊界、Unix 檔案權限、清理、具冪等性的撤銷、上傳策略轉送，以及零秒到期的拒絕。

## 介面文案與語言

`lumora_core::i18n::Msg` 中的分享 key 已提供英文、簡體中文和繁體中文。新安裝仍透過 `LanguagePref::English` 預設使用英文。這些 key 已可供後續設定頁或快速存取整合使用。本切片沒有加入網路開關，也不會把儲存憑據寫入設定。

## 後續範圍

下一切片可以把分享操作加入快速存取卡片和歷史視窗。它應傳入最終匯出的檔案，使用使用者選擇的 `ShareOptions`，只複製 `ShareLink.url`，並保留撤銷所需的連結記錄。具體的 S3/R2 客戶端隨後實作 `S3CompatibleStore`，無需改動截圖或匯出程式碼。
