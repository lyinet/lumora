# Export queue · 导出队列 · 匯出佇列

## English

1. Open **Capture History** (⌥⇧H). Select saved screenshots or recordings. **Select All** includes all filtered matches, including later pages. Choose **Export…** and a destination folder.
2. Lumora copies saved PNG, MP4, MOV and M4V files unchanged in history order. The folder chooser shows the counts to export and skip. Editable documents, original images embedded in them, event logs and transcripts are excluded. You can close History or add more batches to the queue.
3. The menu bar’s **Export Queue…** shows progress by file. **Cancel Remaining** stops unfinished work across batches and keeps completed copies. The current system write may need to finish. When idle, review the latest run, reveal its last saved file in Finder, or use **Retry Failed…** to choose a folder for just the failures. A new run replaces this summary.

Each batch with successful copies saves **`Lumora Export.json`** in the chosen folder. Its UTF-8 JSON array lists only successful copies in history order. Each entry contains the actual `file_name` after numbering, `created_at` (Unix seconds, UTC), `tags` and `ocr_text` from History at selection time. Unavailable OCR is `null`, and a scan that found no text gives `""`. Review tags and OCR before sharing the folder. The manifest omits source paths.

**Export Queue…** lists each failed file and its reason, plus manifest locations or write errors. A failed copy does not block later items. A retry creates its own manifest. Cancelling a batch or copying no files produces no new manifest. Completed batches keep their manifests. The same no-overwrite rule applies to manifests, e.g. `Lumora Export (2).json`.

Existing names get a numbered suffix such as ` (2)`. If the name would exceed 255 UTF-8 bytes, Lumora shortens the stem at a character boundary, keeping the number and extension intact. Each copy is written to a private temporary file, then published with a hard link to that copy. Choose a writable volume that supports hard links. Missing, empty, changed, or symlinked sources can fail individually. If edited, reopen History and select the new revision. Lumora compares size and modification time against History, without a content hash. The queue is in memory. Let it finish before quitting. An interruption can leave hidden `.lumora-export-*.tmp` files.

## 简体中文

1. 打开**截图历史**（⌥⇧H），勾选已保存的截图或录屏。**全选**包含筛选结果的后续页面。点按**导出…**并选择目标文件夹。
2. 系统按历史顺序原样复制已保存的 PNG、MP4、MOV 和 M4V。文件夹选择框显示待导出和跳过的数量。可编辑文档、内嵌原图、事件日志和转录稿均不导出。可以关闭历史窗口，也可以继续追加批次。
3. 菜单栏的**导出队列…**按文件显示进度。**取消剩余任务**会停止所有批次中未完成的任务，并保留已完成的副本。当前系统写入可能需要先结束。队列空闲后可查看本轮汇总、在访达中定位最后导出的文件，或用**重试失败项…**仅为失败项重选文件夹。新一轮导出会替换汇总。

每批有成功副本时，目标文件夹中会同步生成 **`Lumora Export.json`**。这个 UTF-8 JSON 数组按历史顺序只列出成功项。每项包含编号后的实际文件名 `file_name`、创建时间 `created_at`（UTC 的 Unix 秒数）、标签 `tags` 和 OCR 文字 `ocr_text`。标签和文字取自选择导出时的历史记录。尚无 OCR 数据时为 `null`，已识别但没有文字时为 `""`。清单不含源路径。分享文件夹前请检查标签和 OCR 文字。

**导出队列…** 逐项列出失败文件及原因，并显示清单位置或写入错误。单项失败不影响后续导出。重试会生成独立清单。批次取消或没有成功副本时不会生成新清单。已完成批次的清单会保留。清单重名也会自动编号，例如 `Lumora Export (2).json`。

重名文件自动加上 ` (2)` 等编号。若文件名超过 255 个 UTF-8 字节，Lumora 会按字符边界缩短主名，保留完整编号和扩展名。每个副本先写入私有临时文件，再通过该副本的硬链接发布。请选择可写且支持硬链接的磁盘。源文件缺失、为空、已更改或为符号链接时可能单项失败。编辑后请重新打开历史并选择新版本。系统按历史记录中的大小与修改时间检查，不计算内容哈希。队列只保存在内存中，请等待完成再退出。意外中断可能留下隐藏的 `.lumora-export-*.tmp` 文件。

## 繁體中文

1. 開啟**截圖歷史**（⌥⇧H），勾選已儲存的截圖或錄影。**全選**包含篩選結果的後續頁面。按一下**匯出…**並選擇目標資料夾。
2. 系統依歷史順序原樣複製已儲存的 PNG、MP4、MOV 和 M4V。資料夾選擇視窗顯示待匯出與略過的數量。可編輯文件、內嵌原圖、事件記錄和逐字稿均不匯出。可以關閉歷史視窗，也可以繼續加入批次。
3. 選單列的**匯出佇列…**依檔案顯示進度。**取消剩餘工作**會停止所有批次中未完成的工作，保留已完成的副本。目前的系統寫入可能需要先結束。佇列閒置後可查看本輪摘要、在訪達中顯示最後匯出的檔案，或使用**重試失敗項目…**僅為失敗項目重選資料夾。新一輪匯出會取代摘要。

每批有成功副本時，目標資料夾中會同步產生 **`Lumora Export.json`**。這個 UTF-8 JSON 陣列依歷史順序只列出成功項目。每項包含編號後的實際檔名 `file_name`、建立時間 `created_at`（UTC 的 Unix 秒數）、標籤 `tags` 和 OCR 文字 `ocr_text`。標籤和文字取自選擇匯出時的歷史記錄。尚無 OCR 資料時為 `null`，已辨識但沒有文字時為 `""`。清單不含來源路徑。分享資料夾前請檢查標籤和 OCR 文字。

**匯出佇列…** 逐項列出失敗檔案及原因，並顯示清單位置或寫入錯誤。個別失敗不影響後續匯出。重試會產生獨立清單。批次取消或沒有成功副本時不會產生新清單。已完成批次的清單會保留。清單同名也會自動編號，例如 `Lumora Export (2).json`。

同名檔案自動加上 ` (2)` 等編號。若檔名超過 255 個 UTF-8 位元組，Lumora 會依字元邊界縮短主檔名，保留完整編號和副檔名。每個副本先寫入私有暫存檔，再透過該副本的硬式連結發布。請選擇可寫入且支援硬式連結的磁碟。來源檔案遺失、為空、已變更或為符號連結時可能個別失敗。編輯後請重新開啟歷史並選取新版本。系統依歷史記錄中的大小與修改時間檢查，不計算內容雜湊。佇列僅保存在記憶體中，請等候完成再結束。意外中斷可能留下隱藏的 `.lumora-export-*.tmp` 檔案。
