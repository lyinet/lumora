# Capture History · 截图历史 · 截圖歷史

[English](#english) · [简体中文](#简体中文) · [繁體中文](#繁體中文)

## English

**Organize… → Screenshot Inbox…**  Review unclassified screenshots across the library, newest first. **P** opens **Add to Project…** and **T** opens **Add Tag…**. Choose a name or type one, then press **Add and Continue**. While editing, letters enter text and Esc returns to the card.

Check one PNG in Capture History and choose **Organize… → Screenshot Metadata Inspector…**. Review the source app, window, capture time (UTC), pixel dimensions and embedded data. Compare the byte counts before choosing **Export Stripped Copy…** or **Export Exact Copy…**. The stripped copy removes text, EXIF, resolution, color profiles and other optional PNG data. It preserves pixel samples and transparency. Colors may look different without a profile. Visible text remains. The exact copy preserves every byte. Choose a new PNG name. Neither option adds library fields or changes the source or history index.

Use a static PNG. A missing or mismatched source appears as **Not recorded**. The inspector counts embedded text and EXIF blocks without displaying their contents. Choose a destination with no existing file or matching .lumora document.

In Capture History, choose **Organize… → Screenshot Library Audit…**. The report covers all unarchived screenshots, even those hidden by filters. A screenshot can appear in several groups.

- **Broken references** shows missing files and document links. Remove a missing entry only when both files are absent, or clear a missing document link while keeping its PNG. Uncertain references are read-only.
- **Untagged screenshots** lists screenshots with no tags. Enter a tag when reviewing the action.
- **Exact duplicates** counts byte-identical PNG groups and extra copies. Review the retained copy before archiving another. Favorites take priority, followed by tagged screenshots and then the newest capture.
- **Large files** lists PNGs of **10 MiB or more** and their combined size. Archiving hides an item from the active library and leaves the file in place. Favorites and retained copies are protected from archiving.

Check findings across groups and pages, then choose **Review Queue…**. Choose **Apply This Action** or **Skip** for each item. Two archive requests for the same screenshot run once. **Stop Queue** discards pending actions. Each completed action is saved separately. Use **Organize… → Undo Last Audit Action…** and confirm **Undo Action** to reverse one step at a time during this session.

On a card, use **F** for **Favorite**, **A** for **Archive**, **S** for **Skip** and **U** for **Undo Last Step**. Undo also works after the last card. After sorting at least one screenshot, Return activates **Save**. Esc with pending edits offers **Continue Review** or **Discard Changes**. Skips return next time. [QA checklist](inbox-metadata-qa.md)

**Organize… → Project Workspace…**  Check screenshots with **Space**. Pick a project or choose **New Project…**, then **Add Checked Screenshots** or **Remove Checked Screenshots** and **Save**. **Pin**, **Rename…**, **Archive** and **Unarchive** keep the members. **Delete Project…** preserves all files and other memberships.

**Review Comments**  Press **Return** to open a screenshot in the editor. Click the toolbar speech bubbles, then click the original to comment. Shift-click to overlap pins. Click a sidebar row to locate a pin. Choose **Reply…**, **Resolve**, **Reopen** or **Export Markdown…**. Save the editable document with **⌘S**. **Esc** closes the sidebar. [QA checklist](projects-review-qa.md)

Open Capture History with **⌥⇧H**. The first thumbnail gets a thicker focus border when the first results arrive, unless you have already focused another control. **⌘F** selects the search text. **⌘⇧F** moves to the first result. While composing text, finish the composition first.

Use spaces or `AND` to require every keyword. Separate alternatives with `OR`. For example, `font AND missing OR error` finds items containing both “font” and “missing”, or items containing “error”. Each word can match a file name, captured window title, custom title, note, tag or any part of the indexed OCR text. Operators are case-insensitive and need spaces on both sides. Cards highlight the matching context, preferring OCR. Hover over a clipped snippet to read it.

**OCR search matches**  Click a screenshot thumbnail or focus it and press **Return**. The view scrolls to the first match. **Previous Match** and **Next Match** follow reading order and wrap at either end. **Match 3/12** means the third match in this screenshot. Choose **Open in Editor** to edit the capture, or close the view to return to the results.

Lumora estimates word positions from text boxes recognized on this Mac. Highlights leave the image and OCR index untouched. A metadata-only result opens normally. If coordinates are unavailable or the new reading disagrees with the saved text, Lumora opens the whole capture in the editor.

**Text only** limits the expression to recognized text. Leave the query blank in this mode to see all images with text. Counts cover all filtered pages. Clearing the search keeps other filters. Results update as background OCR finishes.

Click **Copy Text** below a screenshot or a standalone document to copy plain text with line breaks. If the text is missing or may be truncated, Lumora recognizes the saved image again. History keeps up to 20,000 characters per item in the local `history.json` index. Recordings have no Copy Text action.

**Arrange annotations**  In the editor, open **Annotation Layers…** and check visible, unlocked layers across pages. Unchecked layers stay in place. If a checked layer is hidden, show it or uncheck it before arranging.

- Check at least two layers. **Align Left**, **Center Horiz.** and **Align Right** use the combined width. **Align Top**, **Center Vert.** and **Align Bottom** use the combined height.
- Check at least three layers. **Space Horiz.** or **Space Vert.** keeps the two end layers fixed and makes the gaps between edges equal, even for different sizes.
- **Snap Checked** moves one or more layers to the nearest grid points. It works with automatic snapping off. Close the list with **Done** and press **⌘Z** once to undo the last arrangement.

Each editor starts with **Grid Snap Off**. Click it to switch to **Grid Snap On ✓**. Set **Spacing…** to 1–512 document points (default 8). The grid starts at the top left of the uncropped image. Drawing and dragging snap to it. Freehand samples, cropping, alignment and distribution keep their exact coordinates. Changing the grid settings leaves existing layers in place.

**Organize… → Auto-Tag Rules…**  Choose **Add Rule**, then **Add or Edit Rule…**. Enter at least one condition and one tag. A rule matches when all its conditions hold. OCR and window title searches ignore case and accept literal text up to 128 characters each. Tag status checks the original tags. Save up to 32 rules locally in `history-tag-rules.json`. Each tag can contain up to 64 characters. Editing or deleting a rule leaves existing tags intact.

**Preview All Rules…** checks every unarchived screenshot, regardless of filters or checks. Each page shows up to eight thumbnails and the missing tags from matching rules. Uncheck a row to skip it. Favorites stay locked. All existing tags are treated as manual, so check each tagged screenshot you want to include. Choose **Apply Tags** and confirm the final list. **Organize… → Undo Last Auto-Tag Batch…** restores the last successful batch in this session. A conflict stops the whole operation.

**Organize… → Window Timeline…**  Press **Space** to check one window screenshot. **Same Window** matches the saved title and app. **Same App** follows an app across title changes. Only groups supported by the saved source are available. The timeline includes filtered-out captures in the same section. ★ marks the checked screenshot. Pick a pair by time or use **Previous Pair** and **Next Pair**. Red − lines were removed and green + lines were added. A single screenshot or missing OCR gets an explanation. **Open Earlier** and **Open Later** use the editor and prefer a linked `.lumora` document.

**Batch annotation templates**  Press **Space** to check screenshots across pages. Choose **Annotate with… → Apply Template to Checked Items…** and pick a saved template. Choose **Preview Each Item…** to compare the next-mark style for up to eight thumbnails per page. Choose **Apply to Checked Items** on the last page or cancel without saving. The report lists skipped files and reasons. Existing marks and original files stay intact.

Choose **Annotate with… → Undo Last Template Batch… → Restore All Styles** to undo the most recent batch that changed styles in this session. This also works for template removal and requires no selection. A conflict prevents the entire restore.

**Batch watermark**  Press **Space** to check up to 64 PNG screenshots across pages. Choose **Organize… → Batch Watermark…**. Enter up to 120 characters on one line. Choose a position in the 3 × 3 grid, opacity (1–100%), font size (6–256 px) and margin (0–4096 px). **Preview and Review** shows the first match and the full list. **Edit Watermark** returns to settings. **Create Copies…** opens the folder picker. Confirm to add new PNGs to History. Check each row for the new filename or a failure reason. Originals stay intact.

The preview lists the top-left pixel of the watermark as x and y, measured from the top left of each screenshot. Centering ignores the margin on that axis. If no image fits, reduce the font size or margin. A failed file does not block the others. For example, a copy of `demo.png` is named `demo-wm-1.png`. If that name is taken, Lumora tries the next number.

**Compare screenshots**  Press **Space** to check 2–9 PNG screenshots. Choose **Organize… → Compare Screenshots…**. The filtered list determines the order across pages. **Grid** uses two columns for 2–4 images and three for 5–9. **Horizontal** and **Vertical** use one row or column. Images stay centered at original size. **Gap (px)** accepts 0–4096 (default 16). **Background** takes `#RRGGBB` (default `#FFFFFF`).

Each cell starts with **Filename**. Choose **No title** or **Custom** for a single line of 1–120 characters. Long titles may be shortened in the middle. Check the live preview and pixel dimensions, then choose **Export PNG…** with an unused name. The new image joins History. Missing, replaced or unverifiable files are listed by position and name. Refresh History and select again. No cell is silently dropped.

**Color picker and palettes**  Check one PNG screenshot and choose **Organize… → Color Picker & Palettes…**. Click or drag on the image and use **← ↑ → ↓** for single-pixel steps. The 9 × 9 grid centers on the original pixel, starting at (0, 0) in the top left. Transparency is composited over white. **Copy HEX**, **Copy RGB** and **Copy HSL** give values such as `#336699`, `rgb(51, 102, 153)` and `hsl(210, 50%, 40%)`.

**New palette…** saves the sampled color under a unique palette name (1–48 characters). Switch palettes with the upper menu. Use **Add color**, or choose a saved color in the lower menu, sample a replacement and click **Replace selected**. **Remove color** removes the selected swatch. **Rename…** and **Delete palette…** apply to the palette. Changes persist locally in `color-palettes.json` beside settings, up to 64 palettes with 64 distinct colors each. Reopen the picker if another process changes the file.

For two sampled or saved colors, choose **Use as text** and **Use as background** in turn. Alternatively, enter two HEX values. **Check contrast** reports the WCAG ratio and the highest level met, or **Below AA**. Normal text needs 4.5∶1 for AA and 7∶1 for AAA. Large text needs 3∶1 and 4.5∶1 respectively. Grades use the full ratio before display truncation.

**Stitch screenshots**  Check 2–64 PNG screenshots and choose **Organize… → Stitch Screenshots…**. The order follows the filtered list across pages. Choose a screenshot and its destination, then click **Move**. Images stay centered at their original size. Set the gap to 0–4096 pixels and the background to `#RRGGBB` (defaults are 0 and `#FFFFFF`).

Choose **Review Overlaps**. Suggestions compare exact rows along the edges of neighboring images of equal width. Enter the number of pixels to remove from the top of each subsequent image. Leaving 0 keeps the entire image. Choose **Export PNG…** and a new filename. The stitched PNG appears in History and the sources stay unchanged.

**Batch redaction**  In the main list, check 1–32 PNG screenshots and choose **Organize… → Batch Redact…**. Turn **Phone numbers**, **Email addresses**, **ID card numbers** and **Bank card numbers** on or off independently. ID matching accepts 15- or 18-character patterns even if the checksum fails. Card matching checks the issuer prefix, length and Luhn checksum. A nearby order or tracking label can suppress a card match. You can also enter comma-separated keywords (case-insensitive) or a case-sensitive regular expression such as `REF-\d+`. Matching runs locally on fresh OCR. The regex supports character classes, anchors, repetition and `|`, without groups or empty matches.

Choose **Preview Matches**. Black masks cover matching OCR blocks. Uncheck individual regions or entire images. Drag to add a mask even if OCR found nothing, or enter up to 64 rectangles per image as `x,y,width,height` in pixels from the top left, separated by semicolons. For example, `10,20,80,30` covers 80 × 30 pixels starting 10 pixels from the left and 20 from the top. To remove a manual mask, delete its coordinates.

Choose **Refresh Preview** and inspect the black areas. Invalid coordinates leave the last valid preview in place and block saving. Choose **Apply Redactions** and a parent folder. If you changed a mask since the last preview, review it again before confirming. Images without active masks are skipped. Lumora adds numbered PNG copies with solid black masks to History and saves them in a new **Lumora Redacted** folder. OCR can miss text. Check each copy before sharing.

The original files and editable documents remain in their original locations. The original entries stay in History by default. If you select **Archive originals after saving copies**, only processed entries move to the archive. To restore them, choose **Organize… → View Archive**, check the originals and choose **Archive → Restore Checked to History**. Restoring keeps the masked copies.

**Review indexed OCR text.** Finish your search, check one screenshot with **Space** and choose **Organize… → Review OCR Words…**. Damaged characters and letter–digit mix-ups such as `he11o` are flagged. If the local Vision reading exactly matches the stored text, words in runs scoring below 80% are also flagged. The score covers the run. Without matching scores, character checks still work. Each occurrence appears once, even when both rules match.

Watch the progress count and check the highlighted word in context. **Confirm** keeps it or accepts your edit. Enter one nonblank line of up to 256 characters. **Ignore** skips just this occurrence. **Accept Remaining** keeps this and all following words unchanged. Confirmations and skips last for this review. If you made corrections, compare the text and choose **Apply OCR Changes** to update `history.json` and refresh search. The result must fit within 20,000 characters. Cancelling or a source or index conflict leaves the review unsaved. **Organize… → Undo Last OCR Replacement** reverses the latest successful review or find-and-replace edit in this session.

**Translate indexed OCR offline.** Check one screenshot with **Space** and choose **Organize… → Translate OCR Text…**. Original and translated lines stay aligned. **Switch Direction** rereads the original in the other direction. The offline dictionary and rules leave unknown words unchanged and send nothing online. **Copy** takes one translated line. **Copy All Translations** includes every page and blank line. The index may stop at 20,000 characters.

In **Glossary…**, enter one English and Chinese pair per line, such as `Save = 存档`. Use each term once per column, with up to 128 pairs and 96 characters per term. **Save** keeps the overrides locally for both directions. Clear and save to reset. If the glossary is unavailable, **Apply** affects only the open panel.

**Manage annotation layers.** Press **Return** to open a screenshot in the editor and click **Annotation Layers…**. The top row is in front. **Hide** excludes the layer from the canvas, copies and exports. Hiding a redaction reveals the original content. Use **Show** to bring it back. **Lock** protects against edits, reordering and deletion. You can still toggle visibility. Choose **Unlock** to edit, ↑ or ↓ to move one place, or **Rename…** to set a single-line name of up to 64 characters. Clear it to reset.

Check unlocked layers across pages, choose **Delete Checked…** and confirm with **Delete Layers**. One **⌘Z** undoes the batch. **Done** closes the list. Save an editable `.lumora` document with **⌘S** to keep names, order, visibility and locks. The versions list shows hidden and locked counts when applicable. Restoring a version restores these properties too.

**Compare saved annotations.** Focus a screenshot with an editable `.lumora` document and press **Return**. Click **Annotation Versions…** on the editor toolbar next to Save. For new captures, enable **Save to disk** and **Also save an editable .lumora document** in **Settings… → General**. Each document shares one original image across up to 32 versions, including the current save, within a 64 MiB header.

Pick a version and choose **Compare**. The list shows the newest version first, UTC time, layers, pen and highlighter strokes, and crop status. **Earlier document** marks a save with no recorded time. Compare **Original image** on the left with **Saved annotations** on the right. **Back to Versions** keeps the selection. When the editor differs, **Restore Version** replaces the layers and crop while keeping beautify settings. **⌘Z** undoes the restore and **⇧⌘Z** redoes it. **⌘S** saves a new version. Closing with unsaved document edits also saves. Merely comparing makes no changes.

For a table, check one screenshot with **Space**, then choose **Organize… → Extract OCR Table…**. In **Review OCR table**, merged text goes in the leftmost covered cell. Fill any missing cells or leave them blank. Under **Copy format**, keep **TSV (spreadsheet)** by default or choose **Markdown table** or **CSV (comma-separated)**. Choose **Copy Table** to copy the edited grid. Markdown uses the first row as the header. A missing middle cell in CSV looks like `Tea,,4.50`. Edits leave the OCR index unchanged.

**Organize… → Group Similar Screenshots…** compares all unarchived screenshots. Pick a keeper by favorite, time, file size or number. Check only the images to remove, then choose **Include Checked** or **Skip Group**. Favorites and tagged items stay protected. Confirm **Move to Trash** after reviewing paths. Use **Undo Moves** in the result window when available, or restore files from the Finder Trash.

**Organize… → OCR Extraction Workbench…** opens one screenshot checked with **Space**. Indexed OCR is grouped into links, email addresses, dates, amounts, code blocks and table rows. **Copy** keeps the selected row in view. **Copy All** copies values in group order. **Save to Note** appends all groups without replacing the existing note. Reopen the screenshot and use **Organize… → Edit Title and Note…** to read it. The limit is 20,000 characters and 512 results.

**Organize… → Similar Screenshot Cleanup…** compares image hashes and OCR for all unarchived screenshots, even beyond the current filter. Sparse text requires closer image matches. Keep a favorite, the sharpest image, the newest capture or a specific row. Favorites and tagged screenshots stay protected. Select others with **Include Checked** or choose **Skip Group**. Review image and editable document paths, then confirm **Move to Trash**. Use **Undo Moves** immediately or **Organize… → Undo Last Screenshot Cleanup…** followed by **Restore Batch** to restore files and history details. Only the last successful batch is available until quit. Resolve path conflicts before retrying. Finder’s Trash also allows manual recovery.

| With a thumbnail focused | Action |
| --- | --- |
| ← / → | Move in reading order, including across rows |
| ↑ / ↓ | Move by row. Down reaches the last item in a short final row |
| Home / End | First / last loaded result |
| Space | Toggle selection without opening |
| Return / keypad Enter | Show OCR matches when available, open in the editor or play a recording |
| ⌘A / ⌘⇧A | Select / deselect all matches, including unloaded pages |
| ⌘C / ⌘R | Copy the focused capture / show it in Finder |
| ⌘⇧C | Copy text from the focused image |
| ⌘E | Export the selection when it contains items |

Moving past a loaded page with → or ↓ brings in the next page. Changing search terms or the type filter clears selection. Refreshing keeps selections by path while they still match. In search, ⌘A and ⌘C edit text. Esc ends editing, then Esc closes the window. ⌘W closes it directly.

VoiceOver labels identify the action and file name. The thumbnail label includes its selected state. The checkbox and the thumbnail remain separate controls. Use the thumbnail's standard Press action to open it.

## 简体中文

**批量整理… → 截图收件箱…**  按最新优先逐张查看全库未归类截图。按 **P** 打开**加入项目…**，按 **T** 打开**打标签…**。选择或输入名称后点**添加并继续**。输入时字母键用于打字，Esc 返回当前截图。

在截图历史中勾选一张 PNG，选择**批量整理… → 截图元数据检查器…**。查看来源应用、窗口、截图时间（UTC）、像素尺寸和内嵌信息。对比预览中的字节数后，选择**导出剥离副本…**或**导出原样副本…**。 剥离副本会移除文本、EXIF、分辨率、色彩配置等可选 PNG 信息，保留像素与透明度。移除色彩配置可能影响显示效果，画面中的可见文字仍会保留。原样副本逐字节复制。请选择全新的 PNG 文件名。两种方式均不添加历史记录字段，原图和历史索引保持不变。

请使用静态 PNG。来源缺失或不匹配时显示**未记录**。检查器只统计内嵌文本和 EXIF 块数，不展示其内容。请选择没有已有文件或同名 .lumora 文档的目标位置。

在截图历史中选择**批量整理… → 截图库智能巡检台…**。报告覆盖所有未归档截图，包括被筛选条件隐藏的截图。同一张图可以出现在多个分组中。

- **失效引用**列出缺失文件和异常文档关联。确认原图与文档都不存在时可移除索引行。只有文档缺失时可清除关联并保留 PNG。无法确认的引用仅供查看。
- **未标注（无标签）**列出没有标签的截图。逐项确认时输入要添加的标签。
- **完全重复的截图**统计 PNG 文件字节完全相同的组数和多余副本数。归档前核对保留项，依次优先保留收藏项、有标签项和最新截图。
- **超大文件**列出**至少 10 MiB** 的 PNG 及其总大小。归档后截图移出活动列表，原文件留在原处。收藏项和保留副本受归档保护。

跨分组、跨页勾选问题后，选择**查看处理队列…**。逐项选择**执行本项**或**跳过**。同一截图的两次归档请求只执行一次。**停止队列**会丢弃待处理项。已执行的操作逐项保存，本次运行期间可反复选择**批量整理… → 撤销上次巡检操作…**，再确认**撤销操作**，按相反顺序逐项恢复。

在截图页按 **F** **收藏**、**A** **归档**、**S** **跳过**、**U** **撤销上一步**。完成页也可以撤销。已分拣至少一张后，按回车键**保存**。有未保存的更改时，按 Esc 可选择**继续分拣**或**放弃更改**。跳过的截图下次仍会出现。[验收清单](inbox-metadata-qa.md)

**批量整理… → 项目工作区…**  用**空格键**勾选截图，选择项目或**新建项目…**，点击**加入勾选的截图**或**移出勾选的截图**，再点**保存**。**置顶**、**重命名…**、**归档**和**取消归档**均保留成员。**删除项目…**保留所有文件和其他项目关联。

**审阅评论**  按**回车键**在编辑器打开截图。点击工具栏对话气泡，再点原图添加评论。按住 Shift 点击可叠放图钉。点侧栏评论定位图钉，选择**回复…**、**标记已解决**、**重新打开**或**导出 Markdown…**。按 **⌘S** 保存可编辑文档，按 **Esc** 关闭侧栏。[验收清单](projects-review-qa.md)

按 **⌥⇧H** 打开截图历史。首批结果到达时，第一张缩略图的焦点边框会加粗。若你已聚焦其他控件，焦点会留在原处。按 **⌘F** 选中搜索文字，按 **⌘⇧F** 转到首个结果。输入法正在组字时，请先完成输入。

用空格或 `AND` 要求同时匹配，用 `OR` 分隔备选组合。例如 `字体 AND 缺少 OR 错误` 可以找到同时包含「字体」与「缺少」的项目，或含「错误」的项目。每个关键词可匹配文件名、截图时记录的窗口标题、自定义标题、备注、标签或 OCR 全文。运算符不区分大小写，两侧需留空格。卡片优先显示 OCR 上下文并高亮命中词，悬停可查看被截短的片段。

**OCR 搜索命中**  点击截图缩略图，或聚焦后按**回车键**。视图会滚动到第一个命中词。点击**上一条**或**下一条**按阅读顺序跳转，首尾循环。**命中 3/12** 表示当前截图共 12 处命中，正在查看第 3 处。选择**在编辑器中打开**可继续编辑，关闭预览则返回搜索结果。

Lumora 根据本机识别的文字框估算词语位置。高亮不会写入原图或 OCR 索引。仅文件名、标签等元数据命中时直接打开。没有可用坐标或重新识别的文字与索引不一致时，在编辑器中打开整张截图。

勾选**只搜文字**后，组合查询仅匹配识别文字。此时留空可查看所有有文字的图片。计数包含筛选后的所有页面。清空搜索会保留其他筛选。后台 OCR 完成后，结果会随之更新。

点按截图或独立文档下方的**复制文字**，可复制保留换行的纯文本。若缺少识别结果或文字可能被截断，Lumora 会重新识别已保存的图像。本地 `history.json` 索引每项最多保存 20,000 个字符。录屏不提供复制文字操作。

**排列标注**  在编辑器打开**标注图层…**，跨页勾选可见、未锁定的图层。未勾选的图层保持原位。勾选项中有隐藏图层时，先显示它或取消勾选。

- 勾选至少两层。**左对齐**、**水平居中**和**右对齐**以整体宽度为准。**顶部对齐**、**垂直居中**和**底部对齐**以整体高度为准。
- 勾选至少三层。**水平等距分布**或**垂直等距分布**固定两端，即使形状大小不同，相邻边缘的间隙也会相等。
- **勾选项吸附到网格**将一层或多层移到最近的网格点，关闭自动吸附后仍可使用。点**完成**关闭列表，按一次 **⌘Z** 可撤销上一次排列。

每个编辑器初始显示**网格吸附已关闭**，点击切换到**网格吸附已开启 ✓**。点**设置间距…**可选 1–512 个文档点，默认 8 点。绘制与拖动以未裁剪图像左上角为网格原点。自由笔画采样、裁剪、对齐和分布均保留精确坐标。修改网格设置不会移动已有图层。

**批量整理… → 自动标签规则…**  选择**添加规则**，再点**添加或编辑规则…**。填写至少一个条件和一个标签。规则要求所有条件同时满足。OCR 文字和窗口标题按字面包含匹配，忽略大小写，各限 128 个字符。标签状态依据本批操作前的标签判断。最多 32 条规则保存在本机的 `history-tag-rules.json`，每个标签最多 64 个字符。编辑或删除规则会保留已有标签。

**预览全部规则…**会检查所有未归档截图，不受筛选和勾选影响。每页最多显示八张缩略图及各规则命中但尚未添加的标签。取消勾选可跳过该行。收藏项始终锁定，已有标签均按手动标签保护，需逐张勾选才会追加。点击**应用标签**并确认最终清单。通过**批量整理… → 撤销上次自动标签批次…**可恢复本次运行中最近一次成功修改的批次。如遇冲突，整批停止。

**批量整理… → 窗口时间线…**  用**空格**勾选一张窗口截图。**同一窗口**按保存的标题和应用匹配，**同一应用**可跨标题查看。仅提供来源信息支持的分组。时间线包含同一分区中被筛选隐藏的截图，★ 标出勾选项。按时间选择一对截图，或用**上一对**和**下一对**逐对查看。红底 − 表示删除行，绿底 + 表示新增行。仅有一张截图或缺少 OCR 文字时会说明原因。**打开较早截图**和**打开较晚截图**均跳转到编辑器，优先打开配套的 `.lumora` 文档。

**批量标注模板**  用**空格**跨页勾选截图。选择**使用预设标注… → 批量套用标注模板…**，选好已保存的模板后点击**逐张预览…**。每页最多 8 张缩略图，可逐项核对下一笔样式。在最后一页点击**套用到勾选项**，或取消不保存。报告列出跳过项及原因。已有标注与原图保持不变。

选择**使用预设标注… → 撤销上次批量套用… → 恢复全部样式**，可撤销本次运行中最近一次实际更改样式的批次，包括批量移除。无需重新勾选。任何冲突都会阻止整批恢复。

**批量水印**  用**空格**跨页勾选最多 64 张 PNG 截图，选择**批量整理… → 批量水印…**。输入不超过 120 个字符的单行文字，选定九宫格位置，设置不透明度（1–100%）、字号（6–256 像素）和边距（0–4096 像素）。点**预览并核对清单**查看首张命中截图和完整清单。点**修改水印**返回调整。点**生成副本…**并确认目标文件夹后，新 PNG 会加入历史库。原图保持不变，逐项查看新文件名或失败原因。

清单中的 x、y 是水印左上角相对每张截图左上角的像素坐标。居中的方向不使用边距。若没有截图能容纳水印，请减小字号或边距。单项失败不影响其他项。例如，`demo.png` 的副本名为 `demo-wm-1.png`，遇到重名时顺延编号。

**多图拼版对比**  用**空格**勾选 2–9 张 PNG 截图，选择**批量整理… → 多图拼版对比…**。跨页顺序跟随筛选列表。**网格**在 2–4 张时排两列，5–9 张时排三列。**横排**和**竖排**分别为一行和一列。原图按原尺寸居中。**间距 (px)** 可设为 0–4096，默认 16。**背景色**使用 `#RRGGBB`，默认 `#FFFFFF`。

每格默认显示**文件名**，也可选**无标题**或**自定义**。自定义标题为 1–120 个字符的单行文字，过长时可能省略中间部分。确认实时预览和像素尺寸后，点**导出 PNG…** 并选择未占用的名称。新图会加入历史库。若源图缺失、被替换或无法核验，面板会按格号和文件名列出问题并停止导出。请刷新历史库后重新勾选。

**取色与配色板**  勾选一张 PNG 截图，选择**批量整理… → 取色与配色板…**。点按或拖动截图，用 **← ↑ → ↓** 逐像素微调。9 × 9 网格中心对应原图像素，左上角坐标为 (0, 0)。透明区域按白底合成。**复制 HEX**、**复制 RGB** 和**复制 HSL** 分别可得到 `#336699`、`rgb(51, 102, 153)` 和 `hsl(210, 50%, 40%)`。

点**新建配色板…**，输入不重复的名称（1–48 个字符），当前颜色会自动加入。上方菜单可切换配色板。取色后点**添加颜色**，或先在下方菜单选择已存颜色，再取新色并点**替换选中色**。**移除颜色**作用于选中色块。**重命名…** 和**删除配色板…** 作用于整套配色板。更改自动保存到设置文件同目录的 `color-palettes.json`，最多 64 套，每套最多 64 种不同颜色。若文件在外部被修改，请重新打开取色面板。

从截图或已存颜色中依次选两色，分别点**设为文字色**和**设为背景色**，也可直接输入两个 HEX 色值。**检查对比度**会显示 WCAG 比值和最高达标等级，低于门槛时显示**未达到 AA**。普通文字的 AA、AAA 门槛分别为 4.5∶1、7∶1，大号文字分别为 3∶1、4.5∶1。判级使用截断显示前的完整比值。

**多图拼接长图**  勾选 2–64 张 PNG 截图，选择**批量整理… → 多图拼接长图…**。初始顺序与筛选列表一致，支持跨页勾选。选择截图和目标位置，点**移动**调序。图片按原尺寸居中。间距可设为 0–4096 像素，背景色使用 `#RRGGBB`，默认间距为 0，背景色为 `#FFFFFF`。

点**检查重叠区域**。建议值来自相邻等宽图片边缘完全一致的像素行。从第二张起，填写每张顶部要裁掉的像素数，保留 0 即不裁剪。点**导出 PNG…**，选择新文件名。长图自动加入历史库，原图保持不变。

**批量敏感信息打码**  在历史主列表勾选 1–32 张 PNG 截图，选择**批量整理… → 批量敏感信息打码…**。可分别启停**电话号码**、**邮箱地址**、**身份证号**和**银行卡号**检测。身份证号按 15 或 18 位样式匹配，不验证校验位。银行卡号检查发卡前缀、长度和 Luhn 校验位。号码前有订单或运单标签时可能跳过银行卡匹配。还可输入逗号分隔的关键词（忽略大小写）或区分大小写的正则表达式，例如 `REF-\d+`。识别和匹配均在本机进行，每次重新识别。正则支持字符类、锚点、重复量词和 `|` 分支，不支持括号分组或空匹配。

点**预览命中区域**。黑色遮罩覆盖命中文字块。可逐区或整图取消勾选，即使没有命中也能拖框补区。也可按左上角起算的像素输入 `x,y,宽,高`，每图最多 64 处，用分号分隔。例如 `10,20,80,30` 从距左边 10 像素、距顶部 20 像素处开始，遮盖 80 × 30 像素。删除对应坐标即可移除手动遮罩。

点**刷新预览**核对黑色区域。坐标无效时保留上次有效的预览，修正前无法保存。点**应用打码**并选择父目录。修改遮罩后需再次核对确认。无有效遮罩的图片会跳过。Lumora 在新建的 **Lumora 打码副本** 文件夹中保存带黑色实心遮盖的编号 PNG，并将副本加入历史库。OCR 可能漏识别，分享前请逐张复核。

原文件及可编辑文档保留在原处，原图默认留在历史列表。勾选**保存副本后归档原图**时，仅已处理的原图记录移入归档区。选择**批量整理… → 查看归档区**，勾选原图，再选**归档区 → 将勾选项恢复到历史列表**。恢复后打码副本仍保留。

**核对 OCR 索引文字。** 先完成搜索，用**空格**勾选一张已有 OCR 文字的截图，选择**批量整理… → OCR 词语质检…**。队列会标出损坏的字符和疑似字母数字混淆的词，例如 `he11o`。本机 Vision 复核结果与索引文字完全一致时，也会标出置信度低于 80% 的识别片段中的词。分数属于整个片段。缺少分数或文字不一致时仍按字符规则筛选。同一处只核对一次，同词在不同位置可分别处理。

查看进度与高亮词的上下文。点**确认**保留原文，先编辑再确认即可修正。修正限一行，不能为空，最多 256 个字符。**忽略**只跳过此处，**接受剩余项**保留当前及后续词的原文。确认与忽略只对本次质检有效。有修正时核对修改前后的文字，点**确认修改 OCR**写入 `history.json` 并刷新搜索。单项结果最多 20,000 个字符。取消、源文件变更或索引冲突时不写入。**批量整理… → 撤销上次 OCR 替换**可撤销本次运行中最近一次成功的质检修正或查找替换。

**离线翻译 OCR 文字。** 按**空格**勾选一张有 OCR 索引文字的截图，选择**批量整理… → OCR 文字翻译对照…**。原文与译文逐行对齐。点**切换方向**可从原文重新进行中英互译。面板标明离线模式，本机词典和规则未收录的词保留原文，文字不会上传。**复制**只复制一行译文，**复制全部译文**涵盖所有页面并保留空行。索引可能只保留前 20,000 个字符。

在**术语表…**中每行填写一组，例如 `Save = 存档`。左边英文，右边中文，每列不能重复。最多 128 组，每个术语最多 96 个字符。点**保存**即可在本机双向覆盖内置译法，清空后保存可重置。本机术语表不可用时，**应用**仅对本次面板生效。

**管理标注图层。** 按**回车键**在编辑器打开截图，点**标注图层…**。最上层排在首行。**隐藏**会让该图层从画布、复制图像及导出图像中消失，隐藏打码会露出原文。点**显示**可恢复。**锁定**后仍可切换显隐，但不能编辑、调序或删除。点**解锁**恢复编辑，用 ↑ 或 ↓ 移动一层。点**重命名…**输入最多 64 个字符的单行名称，留空可恢复默认名称。

跨页勾选未锁定图层，点**删除勾选图层…**，再点**删除图层**确认。按一次 **⌘Z** 可撤销整批删除。点**完成**关闭列表。用 **⌘S** 保存可编辑的 `.lumora` 文档以保留名称、顺序、显隐和锁定状态。版本列表会在有隐藏或锁定图层时显示数量，恢复版本会一并恢复这些属性。

**对比标注版本。** 聚焦有关联可编辑 `.lumora` 文档的截图，按**回车键**。点击编辑器工具栏保存按钮旁的**标注版本历史…**。要为新截图保留版本，请在**设置… → 通用**中勾选**保存到磁盘**和**同时保存可编辑的 .lumora 文档**。每份文档共用一份原图，含当前版本在内最多保留 32 个版本，受 64 MiB 文件头上限约束。

选择版本并点**对比**。列表从新到旧显示版本号、UTC 时间、图层数、画笔与荧光笔总笔画数和裁剪标记。缺少保存时间时显示**旧版文档**。左侧是**原图**，右侧是**已保存的标注**。点**返回版本列表**可保留当前选择。图层或裁剪有差异时，点**恢复此版本**替换两者，当前美化设置保持不变。按 **⌘Z** 撤销整次恢复，按 **⇧⌘Z** 重做。按 **⌘S** 会保存为新版本，关闭窗口时若有未保存的文档修改也会保存。仅查看对比不会修改文件。

按**空格**勾选一张截图，选择**批量整理… → 提取 OCR 表格…**。在**核对 OCR 表格**中，跨列文字放在最左格，空格可补填或留空。在**复制格式**中保留默认的 **TSV（电子表格）**，或选择 **Markdown 表格**、**CSV（逗号分隔）**，再点**复制表格**。Markdown 使用首行作为表头。CSV 中间缺一格时形如 `Tea,,4.50`。修正不会修改 OCR 索引。

**批量整理… → 近重复截图分组…** 会比较全部未归档截图。按收藏、时间、文件大小或编号选择保留项，只勾选要移走的截图，再点**加入勾选项**或**跳过此组**。收藏和带标签的截图始终受保护。核对路径后确认**移到废纸篓**。可用时请在结果窗口点**撤销移除**，也可从访达的废纸篓恢复文件。

用**空格键**勾选一张截图，选择**批量整理… → OCR 结构化提取工作台…**。索引文字按链接、邮箱、日期、金额、代码块和表格行分组。点**复制**可停留在当前行，**全部复制**按分类顺序复制所有值。**保存到备注**会追加所有分类，保留原备注。重开截图后，可到**批量整理… → 编辑标题与备注…**查看。上限为 20,000 个字符和 512 条结果。

**批量整理… → 近似截图清理助手…**按感知哈希和 OCR 文字比较全部未归档截图，包括筛选范围外的截图。文字不足时采用更严格的画面匹配。可按收藏、最清晰、最新或编号选择保留项。收藏和带标签的截图始终受保护。勾选其他截图后点**加入勾选项**或**跳过此组**，核对图片和可编辑文档路径后确认**移到废纸篓**。可立即点**撤销移除**，或选择**批量整理… → 撤销上次截图清理…**并点**整批恢复**，恢复文件和历史详情。退出前仅保留最近一次成功清理的撤销记录。路径冲突时先移开冲突文件再重试，也可从访达废纸篓手动放回。

| 聚焦缩略图时 | 操作 |
| --- | --- |
| ← / → | 按阅读顺序移动，可跨行 |
| ↑ / ↓ | 按行移动。末行不足一行时，向下可到最后一项 |
| Home / End | 转到已加载结果的首项或末项 |
| 空格键 | 切换勾选状态，保持项目关闭 |
| 回车键 / 小键盘 Enter | 查看可定位的 OCR 命中词、在编辑器中打开或播放录屏 |
| ⌘A / ⌘⇧A | 全选或取消全选所有匹配项，包含未加载页面 |
| ⌘C / ⌘R | 复制焦点所在的项目或在访达中显示 |
| ⌘⇧C | 复制焦点所在图像的文字 |
| ⌘E | 有勾选项时导出所选项目 |

按 → 或 ↓ 越过已加载页面时会加载下一页。更改搜索词或类型筛选会清空选择。刷新时，仍匹配的项目按路径保留勾选状态。在搜索框内，⌘A 和 ⌘C 用于编辑文字。Esc 结束编辑，再按 Esc 关闭窗口。⌘W 可直接关闭窗口。

VoiceOver 标签包含操作和文件名，缩略图标签也会标出已选择状态。复选框和缩略图是两个独立控件。使用缩略图的标准按下操作即可打开项目。

## 繁體中文

**批次整理… → 截圖收件匣…**  從最新的截圖開始，逐張檢視整個歷史庫中尚未分類的截圖。按 **P** 開啟**加入專案…**，按 **T** 開啟**加標籤…**。選取或輸入名稱後按**加入並繼續**。輸入時字母鍵用於打字，Esc 會返回目前的截圖。

在截圖歷史中勾選一張 PNG，選擇**批次整理… → 截圖中繼資料檢查器…**。檢視來源應用程式、視窗、截圖時間（UTC）、像素尺寸及內嵌資訊。比較預覽中的位元組數後，選擇**匯出移除中繼資料的副本…**或**匯出原樣副本…**。 移除中繼資料會清除文字、EXIF、解析度、色彩描述檔等選用 PNG 資訊，保留像素與透明度。移除色彩描述檔可能影響顯示效果，畫面中的可見文字仍會保留。原樣副本逐位元組複製。請選取全新的 PNG 檔名。兩種方式均不加入歷史記錄欄位，原圖與歷史索引保持不變。

請使用靜態 PNG。來源遺失或不符時會顯示**未記錄**。檢查器只統計內嵌文字與 EXIF 區塊數，不顯示內容。請選取沒有現有檔案或同名 .lumora 文件的目的地。

在截圖歷史中選擇**批次整理… → 截圖庫智慧巡檢臺…**。報告涵蓋所有未封存截圖，包括篩選條件隱藏的截圖。同一張圖可出現在多個群組。

- **失效參照**列出遺失的檔案與異常文件關聯。確認原圖與文件都不存在時可移除索引列。只有文件遺失時可清除關聯並保留 PNG。無法確認的參照僅供檢視。
- **未標註（無標籤）**列出沒有標籤的截圖。逐項確認時輸入要加入的標籤。
- **完全重複的截圖**統計 PNG 檔案位元組完全相同的群組數與多餘副本數。封存前請核對保留項目，依序優先保留最愛項目、有標籤的項目及最新截圖。
- **超大檔案**列出**至少 10 MiB** 的 PNG 與總大小。封存後截圖會移出使用中的清單，原檔留在原處。最愛項目與保留副本受到封存保護。

跨群組、跨頁勾選問題後，選擇**檢視處理佇列…**。逐項選擇**執行此項**或**略過**。同一張截圖的兩次封存要求只執行一次。**停止佇列**會捨棄待處理項目。已執行的操作逐項儲存，本次執行期間可重複選擇**批次整理… → 復原上次巡檢操作…**，再確認**復原操作**，依相反順序逐項還原。

在截圖頁按 **F** **加入最愛**、**A** **封存**、**S** **略過**、**U** **復原上一步**。完成頁也可復原。已分類至少一張後，按 Return **儲存**。有未儲存的變更時，按 Esc 可選擇**繼續分類**或**捨棄變更**。略過的截圖下次仍會出現。[驗收清單](inbox-metadata-qa.md)

**批次整理… → 專案工作區…**  用**空白鍵**勾選截圖，選取專案或**新增專案…**，按**加入勾選的截圖**或**移出勾選的截圖**，再按**儲存**。同一張截圖可加入多個專案。專案依時間由新到舊列出全部截圖，顯示數量及總大小。**置頂**、**重新命名…**、**封存**和**取消封存**都會保留成員。**刪除專案…**保留所有檔案和其他專案關聯。

**審閱留言**  按 **Return** 在編輯器開啟截圖。按工具列的對話氣泡，再按原圖新增留言，作者可留空。按住 Shift 點按可重疊圖釘。按側欄留言定位圖釘，選擇**回覆…**、**標記已解決**、**重新開啟**或**匯出 Markdown…**。清單含原圖位置、狀態、作者與回覆。新截圖請啟用儲存至磁碟及同時儲存可編輯文件，按 **⌘S** 儲存，重開 `.lumora` 可繼續審閱。按 **Esc** 關閉側欄。[驗收清單](projects-review-qa.md)

按 **⌥⇧H** 開啟截圖歷史。第一批結果載入時，第一張縮圖的焦點框會加粗。若已聚焦其他控制項，焦點會留在原處。按 **⌘F** 選取搜尋文字，按 **⌘⇧F** 移至第一個結果。輸入法正在組字時，請先完成輸入。

**OCR 搜尋結果**  按一下截圖縮圖，或將焦點移到縮圖後按 **Return**。畫面會捲動至第一個符合的詞語。按**上一筆**或**下一筆**依閱讀順序跳轉，首尾循環。**符合項目 3/12** 表示這張截圖共有 12 筆，目前顯示第 3 筆。選擇**在編輯器中開啟**可繼續編輯，關閉預覽則返回搜尋結果。

Lumora 根據本機辨識的文字框估算詞語位置。醒目標示不會寫入原圖或 OCR 索引。僅檔名、標籤等中繼資料符合時直接開啟。沒有可用座標或重新辨識的文字與索引不一致時，會在編輯器中開啟整張截圖。

以空格分隔關鍵字，每個詞可比對檔名、截圖時記錄的視窗標題、自訂標題、備註、標籤或 OCR 全文。清空搜尋會保留其他篩選。勾選**僅搜尋文字**後，所有關鍵字都須在辨識文字中出現。搜尋欄留空可列出有文字的影像。切換此選項會清除選取，背景辨識完成後會自動顯示新符合的項目。

按一下截圖或獨立文件下方的**複製文字**，即可複製保留換行的純文字。若缺少辨識結果或文字可能遭到截斷，Lumora 會重新辨識已儲存的影像。本機 `history.json` 索引每個項目最多儲存 20,000 個字元。錄影不提供複製文字操作。

**排列標註**  在編輯器開啟**標註圖層…**，跨頁勾選可見、未鎖定的圖層。未勾選的圖層保持原位。若勾選項目中有隱藏圖層，請先顯示該圖層或取消勾選。

- 勾選至少兩層。**靠左對齊**、**水平置中**與**靠右對齊**以整體寬度為準。**靠上對齊**、**垂直置中**與**靠下對齊**以整體高度為準。
- 勾選至少三層。**水平等距分佈**或**垂直等距分佈**固定兩端，即使形狀大小不同，相鄰邊緣的間距也會相等。
- **勾選項吸附至格線**將一層或多層移到最近的格線交點，關閉自動吸附後仍可使用。按**完成**關閉清單，按一次 **⌘Z** 可復原上一次排列。

每個編輯器起初顯示**格線吸附已關閉**，按一下切換到**格線吸附已開啟 ✓**。按**設定間距…**可選 1–512 個文件點，預設 8 點。繪製與拖曳以未裁剪圖片左上角為格線原點。自由筆畫取樣、裁剪、對齊與分佈均保留精確座標。修改格線設定不會移動現有圖層。

**批次整理… → 自動標籤規則…**  選擇**新增規則**，再按**新增或編輯規則…**。填寫至少一個條件和一個標籤。規則要求所有條件同時符合。OCR 文字和視窗標題按字面包含比對，忽略大小寫，各限 128 個字元。標籤狀態依本批操作前的標籤判斷。最多 32 條規則儲存在本機的 `history-tag-rules.json`，每個標籤最多 64 個字元。編輯或刪除規則會保留已有標籤。

**預覽全部規則…**會檢查所有未封存截圖，不受篩選和勾選影響。每頁最多顯示八張縮圖及各規則符合但尚未加入的標籤。取消勾選可略過該列。最愛項目一律鎖定，已有標籤均視為手動標籤，需逐張勾選才會加入。按**套用標籤**並確認最終清單。透過**批次整理… → 復原上次自動標籤批次…**可還原本次執行期間最近一次成功變更的批次。如有衝突，整批停止。

**批次整理… → 視窗時間軸…**  用**空白鍵**勾選一張視窗截圖。**同一視窗**依儲存的標題和應用程式比對，**同一應用程式**可跨標題檢視。僅提供來源資訊支援的分組。時間軸包含同一分區中被篩選隱藏的截圖，★ 標示勾選項目。依時間選擇一對截圖，或用**上一對**和**下一對**逐對檢視。紅底 − 表示刪除行，綠底 + 表示新增行。僅有一張截圖或缺少 OCR 文字時會說明原因。**開啟較早截圖**和**開啟較晚截圖**均會進入編輯器，優先開啟配套的 `.lumora` 文件。

**批次標註範本**  用**空白鍵**跨頁勾選截圖。選擇**使用預設標註… → 批次套用標註範本…**，選好已儲存的範本後按**逐張預覽…**。每頁最多 8 張縮圖，可逐項核對下一筆樣式。在最後一頁按**套用至勾選項目**，或取消不儲存。報告列出略過項目及原因。現有標註與原圖維持不變。

選擇**使用預設標註… → 復原上次批次套用… → 還原全部樣式**，即可復原本次執行中最近一次實際變更樣式的批次，包括批次移除。無須重新勾選。任何衝突都會阻止整批還原。

**批次浮水印**  用**空白鍵**跨頁勾選最多 64 張 PNG 截圖，選擇**批次整理… → 批次浮水印…**。輸入不超過 120 個字元的單行文字，選定九宮格位置，設定不透明度（1–100%）、字級（6–256 像素）與邊距（0–4096 像素）。按**預覽並核對清單**查看首張符合的截圖與完整清單。按**編輯浮水印**返回調整。按**建立副本…**並確認目的檔案夾後，新 PNG 會加入歷史庫。原圖保持不變，可逐項查看新檔名或失敗原因。

清單中的 x、y 是浮水印左上角相對每張截圖左上角的像素座標。置中的方向不使用邊距。若沒有截圖能容納浮水印，請縮小字級或邊距。單項失敗不影響其他項目。例如，`demo.png` 的副本名稱為 `demo-wm-1.png`，遇到重名時順延編號。

**多圖拼版對比**  用**空白鍵**勾選 2–9 張 PNG 截圖，選擇**批次整理… → 多圖拼版對比…**。跨頁順序依篩選清單而定。**格狀**在 2–4 張時排成兩欄，5–9 張時排成三欄。**橫排**和**直排**分別為一列及一欄。圖片依原始尺寸置中。**間距 (px)** 可設為 0–4096，預設 16。**背景色**使用 `#RRGGBB`，預設 `#FFFFFF`。

每格預設顯示**檔名**，也可選**無標題**或**自訂**。自訂標題為 1–120 個字元的單行文字，過長時可能省略中間部分。確認即時預覽與像素尺寸後，按**匯出 PNG…** 並選擇未使用的檔名。新圖會加入歷史庫。若來源圖片遺失、遭替換或無法驗證，面板會依格號和檔名列出問題並停止匯出。請重新整理歷史庫後再勾選。

**取色與調色盤**  勾選一張 PNG 截圖，選擇**批次整理… → 取色與調色盤…**。點按或拖移截圖，用 **← ↑ → ↓** 逐像素微調。9 × 9 格線中央對應原圖像素，左上角座標為 (0, 0)。透明區域以白底合成。**複製 HEX**、**複製 RGB** 和**複製 HSL** 分別可取得 `#336699`、`rgb(51, 102, 153)` 和 `hsl(210, 50%, 40%)`。

按**新增調色盤…**，輸入不重複的名稱（1–48 個字元），目前顏色會自動加入。上方選單可切換調色盤。取色後按**加入顏色**，或先在下方選單選取已存顏色，再取新色並按**替換所選顏色**。**移除顏色**只移除所選色塊。**重新命名…** 與**刪除調色盤…** 作用於整個調色盤。變更會自動儲存至設定檔同一目錄的 `color-palettes.json`，最多 64 組，每組最多 64 種不同顏色。若檔案遭外部修改，請重新開啟取色面板。

從截圖或已存顏色中依序選兩色，分別按**設為文字色**及**設為背景色**，也可直接輸入兩個 HEX 色值。**檢查對比度**會顯示 WCAG 比值和最高達標等級，低於門檻時顯示**未達 AA**。一般文字的 AA、AAA 門檻分別為 4.5∶1、7∶1，大字分別為 3∶1、4.5∶1。判定等級時採用截斷顯示前的完整比值。

**多圖拼接長圖**  勾選 2–64 張 PNG 截圖，選擇**批次整理… → 多圖拼接長圖…**。初始順序與篩選清單一致，支援跨頁勾選。選擇截圖與目標位置，按**移動**調整順序。圖片依原尺寸置中。間距可設為 0–4096 像素，背景色使用 `#RRGGBB`，預設間距為 0，背景色為 `#FFFFFF`。

按**檢查重疊區域**。建議值來自相鄰等寬圖片邊緣完全相同的像素列。從第二張起，填寫每張頂端要裁掉的像素數，保留 0 即不裁剪。按**匯出 PNG…**，選擇新檔名。長圖會加入歷史庫，原圖保持不變。

**批次敏感資訊打碼**  在歷史主列表勾選 1–32 張 PNG 截圖，選擇**批次整理… → 批次敏感資訊打碼…**。可分別啟用或停用**電話號碼**、**電子郵件地址**、**身分證號碼**和**銀行卡號**偵測。身分證號碼依 15 或 18 位樣式比對，不驗證檢查碼。銀行卡號檢查發卡前綴、長度和 Luhn 檢查碼。號碼前有訂單或運單標籤時可能略過銀行卡比對。也可輸入逗號分隔的關鍵字（忽略大小寫）或區分大小寫的正規表示式，例如 `REF-\d+`。辨識及比對均在本機進行，每次重新辨識。正規表示式支援字元類別、錨點、重複量詞及 `|` 分支，不支援括號分組或空比對。

按**預覽命中區域**。黑色遮罩涵蓋符合的文字區塊。可逐區或整張取消勾選，即使沒有符合的區域也能拖曳補上遮罩。也可依左上角起算的像素輸入 `x,y,寬,高`，每張圖最多 64 處，用分號分隔。例如 `10,20,80,30` 從距左側 10 像素、距頂部 20 像素處開始，遮蓋 80 × 30 像素。刪除對應座標即可移除手動遮罩。

按**重新整理預覽**核對黑色區域。座標無效時保留上次有效的預覽，修正前無法儲存。按**套用打碼**並選擇上層資料夾。修改遮罩後需再次核對確認。沒有有效遮罩的圖片會略過。Lumora 在新建的 **Lumora 打碼副本** 資料夾中儲存帶黑色實心遮蓋的編號 PNG，並將副本加入歷史庫。OCR 可能漏辨識，分享前請逐張複核。

原始檔案及可編輯文件保留在原處，原圖預設留在歷史列表。勾選**儲存副本後封存原圖**時，僅已處理的原圖記錄移入封存區。選擇**批次整理… → 檢視封存區**，勾選原圖，再選**封存區 → 將勾選項目還原到歷史列表**。還原後打碼副本仍保留。

**核對 OCR 索引文字。** 先完成搜尋，用**空白鍵**勾選一張已有 OCR 文字的截圖，選擇**批次整理… → OCR 詞語檢查…**。佇列會標出損壞的字元，以及字母和數字可能混淆的詞，例如 `he11o`。本機 Vision 辨識結果與索引文字完全一致時，也會標出信賴度低於 80% 的辨識片段中的詞。分數屬於整個片段。缺少分數或文字不一致時，仍會依字元規則篩選。同一處只核對一次，相同的詞在不同位置可分別處理。

查看進度與反白詞的上下文。按**確認**保留原文，先編輯再確認即可修正。修正限一行，不能留白，最多 256 個字元。**忽略**只略過此處，**接受剩餘項目**保留目前及後續詞的原文。確認與忽略只對本次檢查有效。有修正時，核對修改前後的文字，按**確認修改 OCR**寫入 `history.json` 並更新搜尋結果。單筆結果最多 20,000 個字元。取消、來源檔案變更或索引衝突時不會寫入。**批次整理… → 復原上次 OCR 取代**可復原本次執行中最近一次成功的詞語修正或尋找與取代。

**離線翻譯 OCR 文字。** 按**空白鍵**勾選一張有 OCR 索引文字的截圖，選擇**批次整理… → OCR 文字翻譯對照…**。原文與譯文逐行對齊。按**切換方向**可從原文重新進行中英互譯。面板會標示離線模式，只使用本機詞典和規則，未收錄的詞保留原文，文字不會上傳。**複製**只複製一行譯文，**複製全部譯文**涵蓋所有頁面並保留空行。索引可能只保留前 20,000 個字元。

在**術語表…**中每行填一組，例如 `Save = 存檔`。左邊英文，右邊中文，每欄不可重複。最多 128 組，每個術語最多 96 個字元。按**儲存**即可在本機雙向覆寫內建譯法，清空後儲存可重設。本機術語表無法使用時，**套用**僅對本次面板生效。

**管理標註圖層。** 按 **Return** 在編輯器開啟截圖，按**標註圖層…**。最上層排在首行。**隱藏**會讓圖層從畫布、複製影像和匯出影像中消失，隱藏遮蔽圖層會露出原始內容。按**顯示**可還原。**鎖定**後仍可切換顯示狀態，但不能編輯、調整順序或刪除。按**解鎖**恢復編輯，用 ↑ 或 ↓ 移動一層。按**重新命名…**輸入最多 64 個字元的單行名稱，留空可還原預設名稱。

跨頁勾選未鎖定圖層，按**刪除勾選圖層…**，再按**刪除圖層**確認。按一次 **⌘Z** 可復原整批刪除。按**完成**關閉清單。用 **⌘S** 儲存可編輯的 `.lumora` 文件以保留名稱、順序、顯示和鎖定狀態。有隱藏或鎖定的圖層時，版本清單會顯示數量，還原版本會一併還原這些屬性。

**比較標註版本。** 將焦點移到有關聯可編輯 `.lumora` 文件的截圖，按 **Return**。按一下編輯器工具列儲存按鈕旁的**標註版本記錄…**。若要為新截圖保留版本，請在**設定… → 一般**勾選**儲存到磁盤**和**同時儲存可編輯的 .lumora 文檔**。每份文件的版本共用一份原圖，含目前版本在內最多保留 32 個版本，受 64 MiB 檔頭上限限制。

選擇版本後按**比較**。清單由新到舊顯示版本號、UTC 時間、圖層數、畫筆與螢光筆總筆畫數和裁切標記。缺少儲存時間時顯示**舊版文件**。左側是**原圖**，右側是**已儲存的標註**。按**返回版本列表**可保留目前的選擇。圖層或裁切範圍有差異時，按**還原此版本**取代兩者，保留目前的美化設定。按 **⌘Z** 復原整次還原，按 **⇧⌘Z** 重做。按 **⌘S** 會儲存為新版本，關閉視窗時若有未儲存的文件修改也會儲存。只查看比較不會修改檔案。

按**空白鍵**勾選一張截圖，選擇**批次整理… → 擷取 OCR 表格…**。在**核對 OCR 表格**中，跨欄文字放在最左格，空白儲存格可補填或留空。在**複製格式**中保留預設的 **TSV（試算表）**，或選擇 **Markdown 表格**、**CSV（逗號分隔）**，再按**複製表格**。Markdown 會將第一列用作標題列。CSV 中間缺一格時形如 `Tea,,4.50`。修正不會變更 OCR 索引。

**批次整理… → 近似截圖分組…** 會比較全部未封存的截圖。依收藏、時間、檔案大小或編號選擇保留項目，只勾選要移走的截圖，再按**加入勾選項目**或**略過此組**。收藏和有標籤的截圖一律保留。核對路徑後確認**移到垃圾桶**。若結果視窗提供**復原移除**，可立即復原，也可從 Finder 的垃圾桶還原檔案。

用**空白鍵**勾選一張截圖，選擇**批次整理… → OCR 結構化擷取工作臺…**。索引文字依連結、電子郵件、日期、金額、程式碼區塊和表格列分組。按**複製**可停留在目前這一列，**全部複製**會依分類順序複製所有值。**儲存至備註**會附加所有分類，保留原備註。重新開啟截圖後，可到**批次整理… → 編輯標題與備註…**查看。上限為 20,000 個字元和 512 筆結果。

**批次整理… → 近似截圖清理助手…**依感知雜湊和 OCR 文字比較所有未封存截圖，包含篩選範圍外的截圖。文字不足時會採用更嚴格的畫面比對。可依收藏、最清晰、最新或編號選擇保留項目。收藏和有標籤的截圖一律保留。勾選其他截圖後按**加入勾選項目**或**略過此組**，核對圖片和可編輯文件路徑後確認**移到垃圾桶**。可立即按**復原移除**，或選擇**批次整理… → 復原上次截圖清理…**並按**整批還原**，還原檔案與歷史詳細資料。結束應用程式前僅保留最近一次成功清理的復原紀錄。路徑衝突時請先移開衝突檔案再試，也可從 Finder 垃圾桶手動放回。

| 聚焦縮圖時 | 操作 |
| --- | --- |
| ← / → | 依閱讀順序移動，可跨列 |
| ↑ / ↓ | 逐列移動。最後一列未滿時，向下可到最後一項 |
| Home / End | 移至已載入結果的第一項或最後一項 |
| 空白鍵 | 切換勾選狀態，維持項目關閉 |
| Return / 數字鍵盤 Enter | 查看可定位的 OCR 搜尋結果、在編輯器中開啟或播放錄影 |
| ⌘A / ⌘⇧A | 全選或取消全選所有符合項目，包含未載入頁面 |
| ⌘C / ⌘R | 複製焦點所在的項目或在 Finder 中顯示 |
| ⌘⇧C | 複製焦點所在影像的文字 |
| ⌘E | 有勾選項目時匯出所選項目 |

按 → 或 ↓ 越過已載入頁面時會載入下一頁。變更搜尋詞或類型篩選會清除選取。重新整理時，仍符合條件的項目會依路徑保留勾選狀態。在搜尋欄內，⌘A 和 ⌘C 用於編輯文字。Esc 結束編輯，再按 Esc 關閉視窗。⌘W 可直接關閉視窗。

VoiceOver 標籤包含操作和檔案名稱，縮圖標籤也會標示已選取狀態。註記框和縮圖是兩個獨立的控制項。使用縮圖的標準按下操作即可開啟項目。
