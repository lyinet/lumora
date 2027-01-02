# Capture History · 截图历史 · 截圖歷史

[English](#english) · [简体中文](#简体中文) · [繁體中文](#繁體中文)

## English

Open Capture History with **⌥⇧H**. The first thumbnail gets a thicker focus border when the first results arrive, unless you have already focused another control. **⌘F** selects the search text. **⌘⇧F** moves to the first result. While composing text, finish the composition first.

Use spaces or `AND` to require every keyword. Separate alternatives with `OR`. For example, `font AND missing OR error` finds items containing both “font” and “missing”, or items containing “error”. Each word can match a file name, captured window title, custom title, note, tag or any part of the indexed OCR text. Operators are case-insensitive and need spaces on both sides. Cards highlight the matching context, preferring OCR. Hover over a clipped snippet to read it.

**Text only** limits the expression to recognized text. Leave the query blank in this mode to see all images with text. Counts cover all filtered pages. Clearing the search keeps other filters. Results update as background OCR finishes.

Click **Copy Text** below a screenshot or a standalone document to copy plain text with line breaks. If the text is missing or may be truncated, Lumora recognizes the saved image again. History keeps up to 20,000 characters per item in the local `history.json` index. Recordings have no Copy Text action.

For a table, check one screenshot with **Space**, then choose **Organize… → Extract OCR Table…**. In **Review OCR table**, correct cells and choose **TSV (spreadsheet)** or **Markdown table** before **Copy Table**. The first row becomes the Markdown header. Corrections affect this copy only.

**Organize… → Group Similar Screenshots…** compares all unarchived screenshots. Pick a keeper by favorite, time, file size or number. Check only the images to remove, then choose **Include Checked** or **Skip Group**. Favorites and tagged items stay protected. Confirm **Move to Trash** after reviewing paths. Use **Undo Moves** in the result window when available, or restore files from the Finder Trash.

| With a thumbnail focused | Action |
| --- | --- |
| ← / → | Move in reading order, including across rows |
| ↑ / ↓ | Move by row. Down reaches the last item in a short final row |
| Home / End | First / last loaded result |
| Space | Toggle selection without opening |
| Return / keypad Enter | Open in the editor or play a recording |
| ⌘A / ⌘⇧A | Select / deselect all matches, including unloaded pages |
| ⌘C / ⌘R | Copy the focused capture / show it in Finder |
| ⌘⇧C | Copy text from the focused image |
| ⌘E | Export the selection when it contains items |

Moving past a loaded page with → or ↓ brings in the next page. Changing search terms or the type filter clears selection. Refreshing keeps selections by path while they still match. In search, ⌘A and ⌘C edit text. Esc ends editing, then Esc closes the window. ⌘W closes it directly.

VoiceOver labels identify the action and file name. The thumbnail label includes its selected state. The checkbox and the thumbnail remain separate controls. Use the thumbnail's standard Press action to open it.

## 简体中文

按 **⌥⇧H** 打开截图历史。首批结果到达时，第一张缩略图的焦点边框会加粗。若你已聚焦其他控件，焦点会留在原处。按 **⌘F** 选中搜索文字，按 **⌘⇧F** 转到首个结果。输入法正在组字时，请先完成输入。

用空格或 `AND` 要求同时匹配，用 `OR` 分隔备选组合。例如 `字体 AND 缺少 OR 错误` 可以找到同时包含「字体」与「缺少」的项目，或含「错误」的项目。每个关键词可匹配文件名、截图时记录的窗口标题、自定义标题、备注、标签或 OCR 全文。运算符不区分大小写，两侧需留空格。卡片优先显示 OCR 上下文并高亮命中词，悬停可查看被截短的片段。

勾选**只搜文字**后，组合查询仅匹配识别文字。此时留空可查看所有有文字的图片。计数包含筛选后的所有页面。清空搜索会保留其他筛选。后台 OCR 完成后，结果会随之更新。

点按截图或独立文档下方的**复制文字**，可复制保留换行的纯文本。若缺少识别结果或文字可能被截断，Lumora 会重新识别已保存的图像。本地 `history.json` 索引每项最多保存 20,000 个字符。录屏不提供复制文字操作。

按**空格**勾选一张截图，选择**批量整理… → 提取 OCR 表格…**。在**核对 OCR 表格**中修正单元格，选择 **TSV（电子表格）** 或 **Markdown 表格**，再点**复制表格**。Markdown 使用首行作为表头。修正仅影响本次复制。

**批量整理… → 近重复截图分组…** 会比较全部未归档截图。按收藏、时间、文件大小或编号选择保留项，只勾选要移走的截图，再点**加入勾选项**或**跳过此组**。收藏和带标签的截图始终受保护。核对路径后确认**移到废纸篓**。可用时请在结果窗口点**撤销移除**，也可从访达的废纸篓恢复文件。

| 聚焦缩略图时 | 操作 |
| --- | --- |
| ← / → | 按阅读顺序移动，可跨行 |
| ↑ / ↓ | 按行移动。末行不足一行时，向下可到最后一项 |
| Home / End | 转到已加载结果的首项或末项 |
| 空格键 | 切换勾选状态，保持项目关闭 |
| 回车键 / 小键盘 Enter | 在编辑器中打开或播放录屏 |
| ⌘A / ⌘⇧A | 全选或取消全选所有匹配项，包含未加载页面 |
| ⌘C / ⌘R | 复制焦点所在的项目或在访达中显示 |
| ⌘⇧C | 复制焦点所在图像的文字 |
| ⌘E | 有勾选项时导出所选项目 |

按 → 或 ↓ 越过已加载页面时会加载下一页。更改搜索词或类型筛选会清空选择。刷新时，仍匹配的项目按路径保留勾选状态。在搜索框内，⌘A 和 ⌘C 用于编辑文字。Esc 结束编辑，再按 Esc 关闭窗口。⌘W 可直接关闭窗口。

VoiceOver 标签包含操作和文件名，缩略图标签也会标出已选择状态。复选框和缩略图是两个独立控件。使用缩略图的标准按下操作即可打开项目。

## 繁體中文

按 **⌥⇧H** 開啟截圖歷史。第一批結果載入時，第一張縮圖的焦點框會加粗。若已聚焦其他控制項，焦點會留在原處。按 **⌘F** 選取搜尋文字，按 **⌘⇧F** 移至第一個結果。輸入法正在組字時，請先完成輸入。

以空格分隔關鍵字，每個詞可比對檔名、截圖時記錄的視窗標題、自訂標題、備註、標籤或 OCR 全文。清空搜尋會保留其他篩選。勾選**僅搜尋文字**後，所有關鍵字都須在辨識文字中出現。搜尋欄留空可列出有文字的影像。切換此選項會清除選取，背景辨識完成後會自動顯示新符合的項目。

按一下截圖或獨立文件下方的**複製文字**，即可複製保留換行的純文字。若缺少辨識結果或文字可能遭到截斷，Lumora 會重新辨識已儲存的影像。本機 `history.json` 索引每個項目最多儲存 20,000 個字元。錄影不提供複製文字操作。

按**空白鍵**勾選一張截圖，選擇**批次整理… → 擷取 OCR 表格…**。在**核對 OCR 表格**中修正儲存格，選擇 **TSV（試算表）** 或 **Markdown 表格**，再按**複製表格**。Markdown 會將第一列用作標題列。修正僅影響本次複製。

**批次整理… → 近似截圖分組…** 會比較全部未封存的截圖。依收藏、時間、檔案大小或編號選擇保留項目，只勾選要移走的截圖，再按**加入勾選項目**或**略過此組**。收藏和有標籤的截圖一律保留。核對路徑後確認**移到垃圾桶**。若結果視窗提供**復原移除**，可立即復原，也可從 Finder 的垃圾桶還原檔案。

| 聚焦縮圖時 | 操作 |
| --- | --- |
| ← / → | 依閱讀順序移動，可跨列 |
| ↑ / ↓ | 逐列移動。最後一列未滿時，向下可到最後一項 |
| Home / End | 移至已載入結果的第一項或最後一項 |
| 空白鍵 | 切換勾選狀態，維持項目關閉 |
| Return / 數字鍵盤 Enter | 在編輯器中開啟或播放錄影 |
| ⌘A / ⌘⇧A | 全選或取消全選所有符合項目，包含未載入頁面 |
| ⌘C / ⌘R | 複製焦點所在的項目或在 Finder 中顯示 |
| ⌘⇧C | 複製焦點所在影像的文字 |
| ⌘E | 有勾選項目時匯出所選項目 |

按 → 或 ↓ 越過已載入頁面時會載入下一頁。變更搜尋詞或類型篩選會清除選取。重新整理時，仍符合條件的項目會依路徑保留勾選狀態。在搜尋欄內，⌘A 和 ⌘C 用於編輯文字。Esc 結束編輯，再按 Esc 關閉視窗。⌘W 可直接關閉視窗。

VoiceOver 標籤包含操作和檔案名稱，縮圖標籤也會標示已選取狀態。註記框和縮圖是兩個獨立的控制項。使用縮圖的標準按下操作即可開啟項目。
