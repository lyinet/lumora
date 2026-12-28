# 分享連結

在快速存取或截圖歷史中，按一下已匯出檔案的連結圖示。選擇**私密連結**（預選）或**公開連結**，再選擇 1 小時或 7 天（預選）。**複製連結**會建立獨立的本機副本，只將 `file://` 網址放入剪貼簿。無須帳號和伺服器，檔案不會上傳到網際網路。

## 現有路徑稽核

Lumora 目前只寫入本機檔案系統或剪貼簿。

- `apps/lumora/src/capture_flow.rs` 寫入 PNG 截圖並複製到剪貼簿。
- `apps/lumora/src/doc_flow.rs` 在截圖旁寫入可編輯的 `.lumora` 文件。
- `apps/lumora/src/tutorial_flow.rs` 寫入 Markdown 和 HTML 教學，或複製 Markdown。
- `apps/lumora/src/transcribe_flow.rs` 寫入 SRT 和 WebVTT，或複製章節和摘要。
- `apps/lumora/src/clip_flow.rs` 與 `apps/lumora/src/subtitle_flow.rs` 在背景產生剪輯、GIF 和含字幕的錄影檔案。
- `crates/lumora-core/src/lumora_doc.rs` 與 `crates/lumora-core/src/tutorial/export.rs` 負責可移植的序列化和匯出格式。

支援已匯出的 PNG、JPEG、GIF、MP4 和 MOV。請等待匯出完成並先檢查儲存結果。可編輯文件、內嵌原圖和附屬檔案不參與分享。修改或刪除來源檔案後，分享副本仍會保留。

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

整檔或每段 PUT 各自最多嘗試三次。`retry_delay` 預設僅對逾時、連線重設、連線中止與管道中斷重試，依序等待 50、100 毫秒。儲存服務可覆寫該方法分類傳輸錯誤，也可回傳 `None` 避免重複重試。同步呼叫應放在介面執行緒之外。建立、合併、中止與產生連結各至多執行一次。見[分段基準 AR](performance.md#multipart-uploads-second-pass--分享分片第二轮--分享分段第二輪)、[第三輪基準 AZ](performance.md#multipart-uploads-third-pass--分享分片第三轮--分享分段第三輪)以及[短基準 T](performance.md#share-upload-retries--分享上传重试--分享上傳重試)。

## 本機適配器

`LocalFileShareAdapter` 會把一個來源檔案複製到設定根目錄下的新目錄。

```text
<root>/<opaque-id>/payload
<root>/<opaque-id>/share.json
```

清單保存連結和下載元資料，因此測試鉤子可以在讀取時再次驗證策略。ID 使用 Unix `/dev/urandom` 產生 128 位元隨機值，安全隨機來源不可用時發佈會失敗。`open_at` 會拒絕已到期或不相符的連結。`purge_expired` 會刪除已到期的本機目錄。`revoke` 會刪除目錄，重複呼叫也安全。

在 Unix 上，私密載荷使用 `0600`，公開載荷使用 `0644`。本機 URL 是 `file://` URL。這個適配器不會執行 Web 伺服器，也不會使用雲端帳號。

測試使用暫存來源檔案和記憶體中的 `MockStore`。覆蓋私密元資料、到期邊界、Unix 檔案權限、清理、具冪等性的撤銷、上傳策略轉送，以及零秒到期的拒絕。
## 存取與清理

重新啟動後仍可從選單列的**管理本機連結…**重新複製或撤銷。副本儲存在 `~/Library/Application Support/Lumora/Shares`。撤銷會刪除對應副本和清單。剪貼簿寫入失敗時仍可在清單中重試。

本機私密副本的目錄和檔案權限為 `0700/0600`，公開副本為 `0755/0644`，其他使用者也需要能存取上層目錄。兩種清單均為 `0600`。公開檔案連結只在能存取該路徑的環境中有效。應用程式在複製前檢查有效期限。副本實際刪除前，仍可能透過檔案系統直接存取。Lumora 在啟動時檢查，執行期間每分鐘核對時間，僅到期時重新掃描。睡眠、結束執行或檔案系統錯誤會延遲清理。

兩種適配器均支援 `with_policy(SharePolicy)`。`require_private` 可停用公開連結，`max_lifetime_secs` 在寫入前拒絕超限或永久連結，不影響已有連結。應用程式最長允許 7 天。程式庫的預設值仍是公開、7 天。`list` 從相符的清單復原連結，`validate_at` 檢查身分、到期時間和讀取權限，不讀取檔案內容。詳見[短基準](performance.md#share-links--分享链接--分享連結)。

介面提供英文（預設）、簡體中文和繁體中文，保存使用者的語言選擇。S3/R2 仍是供後續用戶端實作的傳輸介面。
