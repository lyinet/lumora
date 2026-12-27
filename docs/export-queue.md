# Export queue · 导出队列 · 匯出佇列

## English

1. Open **Capture History** (⌥⇧H). Select saved screenshots or recordings. **Select All** includes all filtered matches, including later pages. Choose **Export…** and a destination folder.
2. Lumora copies saved PNG, MP4, MOV and M4V files unchanged in history order. The folder chooser shows the counts to export and skip. Editable documents, original images embedded in them, event logs and transcripts are excluded. You can close History or add more batches to the queue.
3. The menu bar’s **Export Queue…** shows progress by file. **Cancel Remaining** stops unfinished work across batches and keeps completed copies. The current system write may need to finish. When idle, review the latest run, reveal its last saved file in Finder, or use **Retry Failed…** to choose a folder for just the failures. A new run replaces this summary.

Existing names get a numbered suffix such as ` (2)`. Each copy is written to a private temporary file, then published with a hard link to that copy. Choose a writable volume that supports hard links. Missing, empty, changed, or symlinked sources can fail individually. If edited, reopen History and select the new revision. Lumora compares size and modification time against History, without a content hash. The queue is in memory. Let it finish before quitting. An interruption can leave hidden `.lumora-export-*.tmp` files.

## 简体中文

1. 打开**截图历史**（⌥⇧H），勾选已保存的截图或录屏。**全选**包含筛选结果的后续页面。点按**导出…**并选择目标文件夹。
2. 系统按历史顺序原样复制已保存的 PNG、MP4、MOV 和 M4V。文件夹选择框显示待导出和跳过的数量。可编辑文档、内嵌原图、事件日志和转录稿均不导出。可以关闭历史窗口，也可以继续追加批次。
3. 菜单栏的**导出队列…**按文件显示进度。**取消剩余任务**会停止所有批次中未完成的任务，并保留已完成的副本。当前系统写入可能需要先结束。队列空闲后可查看本轮汇总、在访达中定位最后导出的文件，或用**重试失败项…**仅为失败项重选文件夹。新一轮导出会替换汇总。

重名文件自动加上 ` (2)` 等编号。每个副本先写入私有临时文件，再通过该副本的硬链接发布。请选择可写且支持硬链接的磁盘。源文件缺失、为空、已更改或为符号链接时可能单项失败。编辑后请重新打开历史并选择新版本。系统按历史记录中的大小与修改时间检查，不计算内容哈希。队列只保存在内存中，请等待完成再退出。意外中断可能留下隐藏的 `.lumora-export-*.tmp` 文件。

## 繁體中文

1. 開啟**截圖歷史**（⌥⇧H），勾選已儲存的截圖或錄影。**全選**包含篩選結果的後續頁面。按一下**匯出…**並選擇目標資料夾。
2. 系統依歷史順序原樣複製已儲存的 PNG、MP4、MOV 和 M4V。資料夾選擇視窗顯示待匯出與略過的數量。可編輯文件、內嵌原圖、事件記錄和逐字稿均不匯出。可以關閉歷史視窗，也可以繼續加入批次。
3. 選單列的**匯出佇列…**依檔案顯示進度。**取消剩餘工作**會停止所有批次中未完成的工作，保留已完成的副本。目前的系統寫入可能需要先結束。佇列閒置後可查看本輪摘要、在訪達中顯示最後匯出的檔案，或使用**重試失敗項目…**僅為失敗項目重選資料夾。新一輪匯出會取代摘要。

同名檔案自動加上 ` (2)` 等編號。每個副本先寫入私有暫存檔，再透過該副本的硬式連結發布。請選擇可寫入且支援硬式連結的磁碟。來源檔案遺失、為空、已變更或為符號連結時可能個別失敗。編輯後請重新開啟歷史並選取新版本。系統依歷史記錄中的大小與修改時間檢查，不計算內容雜湊。佇列僅保存在記憶體中，請等候完成再結束。意外中斷可能留下隱藏的 `.lumora-export-*.tmp` 檔案。
