# Screenshot Inbox, metadata and library audit QA · 截图收件箱、元数据与巡检验收 · 截圖收件匣、中繼資料與巡檢驗收

## English

Use a fresh, isolated library. Start in English even on a Chinese system, then repeat in both Chinese languages. Use only generated PNGs and synthetic source names.

### Screenshot Inbox

1. Create five unclassified screenshots and one each with a star, tag, project or archive flag. Add a recording and a standalone document. Search for a missing name. Open **Organize… → Screenshot Inbox…**. Expect five screenshots, newest first.
2. Use **P** for **Add to Project…**, **T** for **Add Tag…**, **F** for **Favorite**, **A** for **Archive** and **S** for **Skip**. Confirm the final counters show four sorted, one skipped and zero remaining. Press **U** for **Undo Last Step**, verify the fifth screenshot returns and skip it again.
3. Choose **Save**, reopen and expect only the skipped screenshot. Verify the original files are unchanged. Try creating a new project, then press Esc and choose **Discard Changes**. Check that the project and membership were discarded.

4. In the isolated test folder, move a generated PNG and put a symbolic link to it at its old path. Before preview, the card should allow skipping but prevent sorting. Repeat after review and before the queued write. The entire save should stop, including any new project. Verify the original image and index are unchanged.

### Screenshot Metadata Inspector

1. Check one PNG in Capture History and choose **Organize… → Screenshot Metadata Inspector…**. Review the source app, window, capture time (UTC), pixel dimensions and embedded data. Compare the byte counts before choosing **Export Stripped Copy…** or **Export Exact Copy…**. Use a generated RGBA screenshot with text, EXIF and resolution data and an indexed PNG with transparency. Check the displayed dimensions against the file. A missing or mismatched source must show **Not recorded**. Repeat with a PNG without metadata.
2. Save both copies under new names. Compare the sizes with the preview, decode their pixels including alpha, and check the exact copy byte for byte. The stripped file should have only image data and required palette or transparency chunks. Cancel, choose the original, try an occupied path and replace the source before saving. Confirm no files are overwritten and history is unchanged.

### Screenshot Library Audit

1. In an isolated index, create four active rows using generated PNGs. Use one missing PNG with an accessible parent and no document, two identical small PNGs (an older tagged favorite and a newer untagged copy), and a tagged 10 MiB PNG with unique content. Remove the first PNG after indexing. Keep the current index open. Apply a filter hiding all rows.
2. Choose **Organize… → Screenshot Library Audit…**. Expect four screenshots and four findings. **Broken references**, **Untagged screenshots**, **Exact duplicates** and **Large files** each have one finding. Verify one duplicate group and one extra copy. The large-file total should equal the test PNG size. The tagged favorite is the keeper.
3. Check each finding and choose **Review Queue…**. Confirm the index is unchanged. Choose **Apply This Action** once per step. Expect removal of the missing row, a tag on the copy, then the copy and the large PNG archived separately. A blank tag must prompt again. Compare all source files and confirm that the missing PNG was never recreated.
4. Choose **Organize… → Undo Last Audit Action…** and cancel. Then confirm **Undo Action** four times from that menu. Check reverse order and compare the restored index with the original. Change the index externally before another undo. The app should preserve the external edit and the undo record.
5. With eight untagged screenshots, check items on both pages. Try **Skip**, apply one action and choose **Stop Queue**. Only the applied step should persist. Also check a missing document link, an offline folder, a PNG one byte below 10 MiB and a duplicate above that threshold. Only confirmed missing links can be cleared. Two archive requests for one PNG should run once.
6. Index a zero-byte PNG beside a valid untagged screenshot. Repeat with the empty file linked to a missing document. The empty file must appear only under **Broken references** with its checkbox disabled. Tag and undo the valid screenshot. Verify that the empty file and its index entry, including the document link, stay unchanged.

## 简体中文

使用全新的隔离图库，仅用合成 PNG 和虚拟来源名称。中文系统上首次启动仍应显示英文，再切换简体中文和繁体中文重复检查。

### 截图收件箱

1. 准备五张未归类截图，另备已收藏、已打标签、已加入项目和已归档的截图各一张，再加一段录屏和一个独立文档。搜索不存在的名称，打开**批量整理… → 截图收件箱…**。应只看到五张截图，最新的在前。
2. 依次按 **P** **加入项目…**、**T** **打标签…**、**F** **收藏**、**A** **归档**、**S** **跳过**。核对已分拣 4、已跳过 1、剩余 0。按 **U** **撤销上一步**，确认回到第五张，再次跳过。
3. 点**保存**，重开后应只剩跳过的截图。检查原文件未变。尝试新建项目，按 Esc 选择**放弃更改**，确认项目和关联均未保存。

4. 在隔离测试目录内移走合成 PNG，在原路径放置指向它的符号链接。若在预览前操作，该张应可跳过但无法分拣。再在查看后、排队写入前重复操作，整批保存应中止，包括新建项目。核对原图与索引均未改变。

### 截图元数据检查器

1. 在截图历史中勾选一张 PNG，选择**批量整理… → 截图元数据检查器…**。查看来源应用、窗口、截图时间（UTC）、像素尺寸和内嵌信息。对比预览中的字节数后，选择**导出剥离副本…**或**导出原样副本…**。 用带有文本、EXIF 和分辨率信息的合成 RGBA 截图及带透明度的索引色 PNG 核对实际尺寸。来源缺失或不匹配时须显示**未记录**。再用不含元数据的 PNG 复测。
2. 分别用新文件名保存两种副本，核对预览字节数和解码像素（含透明度），逐字节比对原样副本。剥离副本应只保留图像数据及所需的调色板或透明度块。分别测试取消、选择原图、选择已有文件、保存前替换来源。确认文件未被覆盖且历史记录不变。

### 截图库智能巡检台

1. 在隔离索引中用合成 PNG 建立四条未归档记录。一张没有关联文档且上级目录可访问，两张小图字节相同（较早的已收藏且有标签，较新的无标签），另一张是内容不同、有标签的 10 MiB PNG。建索引后移走第一张，保持当前索引打开。筛选到零条结果。
2. 打开**批量整理… → 截图库智能巡检台…**。应显示四张截图、四项问题。**失效引用**、**未标注（无标签）**、**完全重复的截图**、**超大文件**各一项。核对重复组数和多余副本数均为一，超大文件总大小等于测试 PNG 大小。保留项应是较早的收藏图。
3. 分组勾选全部问题，选择**查看处理队列…**，此时索引不变。逐次点击**执行本项**，应依次移除失效索引行、给副本添加标签、归档副本、归档大图。空白标签应要求重新输入。逐一比对原文件，确认未重建缺失的 PNG。
4. 选择**批量整理… → 撤销上次巡检操作…**后取消，再从该菜单分四次确认**撤销操作**。核对逆序恢复和原索引一致。另测撤销前从外部修改索引，外部修改和撤销记录均应保留。
5. 用八张无标签截图跨两页勾选，依次**跳过**、执行一项、**停止队列**。只应保存已执行的一项。另测文档关联失效、目录离线、比 10 MiB 少一个字节的 PNG 和超过阈值的重复图。只有确认缺失的文档关联可清除，同图归档请求只执行一次。
6. 将一个零字节 PNG 与一张正常的无标签截图加入索引，再给空文件关联一个缺失文档复测。空文件应只出现在**失效引用**中，勾选框不可用。给正常截图打标签后撤销，确认空文件、索引行及文档关联均未改变。

## 繁體中文

使用全新的隔離圖庫，僅使用合成 PNG 和虛構的來源名稱。中文系統首次啟動仍應顯示英文，再切換簡體中文與繁體中文重複檢查。

### 截圖收件匣

1. 準備五張未分類截圖，另備已加入最愛、已加標籤、已加入專案和已封存的截圖各一張，再加入一段錄影與一份獨立文件。搜尋不存在的名稱，開啟**批次整理… → 截圖收件匣…**。應只看到五張截圖，最新的在前。
2. 依序按 **P** **加入專案…**、**T** **加標籤…**、**F** **加入最愛**、**A** **封存**、**S** **略過**。核對已分類 4、已略過 1、剩餘 0。按 **U** **復原上一步**，確認回到第五張，再次略過。
3. 按**儲存**，重新開啟後應只剩略過的截圖。檢查原始檔案未變。嘗試新增專案，按 Esc 選擇**捨棄變更**，確認專案和關聯均未儲存。

4. 在隔離測試目錄內移走合成 PNG，在原路徑放置指向它的符號連結。若在預覽前操作，該張應可略過但無法分類。再於檢視後、排隊寫入前重複操作，整批儲存應中止，包括新增專案。確認原圖與索引均未變更。

### 截圖中繼資料檢查器

1. 在截圖歷史中勾選一張 PNG，選擇**批次整理… → 截圖中繼資料檢查器…**。檢視來源應用程式、視窗、截圖時間（UTC）、像素尺寸及內嵌資訊。比較預覽中的位元組數後，選擇**匯出移除中繼資料的副本…**或**匯出原樣副本…**。 使用含文字、EXIF 及解析度資訊的合成 RGBA 截圖和含透明度的索引色 PNG 核對實際尺寸。來源遺失或不符時須顯示**未記錄**。再以不含中繼資料的 PNG 複測。
2. 分別用新檔名儲存兩種副本，比對預覽位元組數和解碼像素（含透明度），逐位元組比對原樣副本。移除中繼資料的副本應只保留影像資料與所需的調色盤或透明度區塊。分別測試取消、選取原圖、選取現有檔案、儲存前替換來源。確認檔案未被覆寫且歷史記錄不變。

### 截圖庫智慧巡檢臺

1. 在隔離索引中用合成 PNG 建立四筆未封存記錄。一張沒有關聯文件且上層目錄可存取，兩張小圖位元組相同（較早的已加入最愛且有標籤，較新的無標籤），另一張是內容不同、有標籤的 10 MiB PNG。建立索引後移走第一張，保持目前索引開啟。篩選至零筆結果。
2. 開啟**批次整理… → 截圖庫智慧巡檢臺…**。應顯示四張截圖、四個問題。**失效參照**、**未標註（無標籤）**、**完全重複的截圖**、**超大檔案**各一項。核對重複群組數與多餘副本數都是一，超大檔案總大小等於測試 PNG 大小。保留項目應是較早加入最愛的截圖。
3. 分組勾選全部問題，選擇**檢視處理佇列…**，此時索引維持不變。逐次按**執行此項**，應依序移除失效索引列、為副本加入標籤、封存副本、封存大圖。空白標籤應要求重新輸入。逐一比對原檔，確認未重建遺失的 PNG。
4. 選擇**批次整理… → 復原上次巡檢操作…**後取消，再從該選單分四次確認**復原操作**。核對反向還原後與原索引一致。另測復原前從外部修改索引，外部修改與復原記錄都應保留。
5. 用八張無標籤截圖跨兩頁勾選，依序**略過**、執行一項、**停止佇列**。只應儲存已執行的一項。另測文件關聯失效、目錄離線、比 10 MiB 少一個位元組的 PNG 及超過門檻的重複圖。只有確認遺失的文件關聯可清除，同圖封存要求只執行一次。
6. 將一個零位元組 PNG 與一張正常的無標籤截圖加入索引，再為空檔案關聯一份遺失的文件後複測。空檔案應只出現在**失效參照**中，核取方塊停用。為正常截圖加入標籤後復原，確認空檔案、索引列及文件關聯均未改變。
