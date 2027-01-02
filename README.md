<p align="center">
  <img src="assets/readme/cover-en.jpg" width="100%" alt="Lumora — Capture beautifully. A 1120 × 700 selection with resize handles and a pixel loupe on macOS.">
</p>

<p align="center">
  <b>English</b> · <a href="README.zh-CN.md">简体中文</a> · <a href="README.zh-TW.md">繁體中文</a> &nbsp;|&nbsp;
  <a href="#install">Install</a> ·
  <a href="#capture-history">Capture History</a> ·
  <a href="#annotation-versions">Annotation versions</a> ·
  <a href="#annotation-templates">Annotation templates</a> ·
  <a href="#screen-recording">Screen recording</a> ·
  <a href="#keyboard-shortcuts">Shortcuts</a> ·
  <a href="#known-limitations">Known limitations</a>
</p>

**Lumora** is a native menu bar app for screenshots and screen recordings on **macOS 14 or later**. Press **⌥⇧4** to capture an area. Drag the result into a message, mark it up for a guide, or find it later with **⌥⇧H** by searching for words in the image.

This guide covers **`main`**. The [workspace version](Cargo.toml) is **0.7.0**. The [v0.7.0 prerelease](CHANGELOG.md) predates the history filters and personal templates described here. Build from source to use them.

## Install

On your Mac, install the Xcode Command Line Tools, then use rustup to install stable Rust. The workspace declares Rust 1.80 as its minimum. Run the build script from the repository root.

```sh
scripts/bundle.sh
```

The [script](scripts/bundle.sh) adds the Rust targets for Apple Silicon and Intel and builds a universal app. It also creates `dist/Lumora-0.7.0.dmg`. Drag `dist/Lumora.app` to Applications and launch that copy from Finder. For a development run, use `cargo run --locked -p lumora`. When running from a terminal, macOS may assign screen access to the terminal.

Untagged local builds use ad-hoc signing by default. Tagged builds require [Developer ID signing and notarization](docs/signing.md). The [Homebrew cask](packaging/homebrew/lumora.rb) is a draft.

**First launch.** Look for Lumora in the menu bar. Choose **Request Access** to grant Screen Recording permission for screenshots, text capture and recording. **Not Now** lets you work with saved files. Reopen [Screen Recording Permission…](docs/onboarding.md#english) from the menu if needed.

New installs start in **English**. In **Settings → General → Language**, choose English, 简体中文, 繁體中文 or System Default. Lumora remembers your choice.

## Capture and share

<p align="center">
  <img src="assets/readme/feature-area.svg" width="48%" alt="A window under the pointer is highlighted with its pixel dimensions.">
  <img src="assets/readme/feature-quick-access.svg" width="48%" alt="Dragging a screenshot from Quick Access into a chat.">
</p>

For a precise crop, drag on the frozen screen and adjust the edges with the loupe. Click a highlighted window to capture it. For a long page, start **Scrolling Capture**, select an area and scroll through it yourself. Press **⌥⇧S** again to finish the stitched image.

By default, Lumora copies the screenshot to the clipboard, saves a PNG with an editable `.lumora` document and shows a **Quick Access** card. Reopen the document from Finder or [Capture History](#capture-history) to adjust the annotations later. Drag the card into another app, open the editor or pin the image above your work. Scroll over a pin to zoom, hold **⌥** while scrolling to adjust opacity and double-click to close.

Need just the words? **Capture Text** (**⌥⇧2**) uses Apple Vision on your Mac. By default it copies the recognized text immediately. The results panel can also turn a table into CSV.

### Correct OCR text before copying

Open **Settings… → Capture → OCR Correction Rules…** and choose **Add Rule**. Enter the misread text in **Find** and the correction in **Replace**. For example, replace `Lurnora` with `Lumora`. Leave **Replace** empty to remove matches. Edit a row, toggle **On**, reorder with ↑ and ↓, or choose **Delete**. **Save** stores the table locally in `ocr-rules.json` next to `settings.toml`. **Cancel** discards the edits.

Enabled rules run once each, from top to bottom. Each rule sees the previous result and matches literal, case-sensitive text. Use up to 64 rules and 256 characters per field on one line. Blank or duplicate Find values and identical Find and Replace values block saving.

With any rule enabled, **Capture Text**, the panel’s **Copy Text**, and **Copy Text** or **Copy Results Text** in Capture History show a preview. Check the matched rules, replacement count and changed lines (− original, + corrected). Choose **Copy Corrected**, **Copy Original** or **Cancel**. If the result is unchanged, blank or exceeds the 1 MiB preview limit, only the original is available. Cancel leaves the clipboard untouched. The panel, history index and structured exports keep the original text.

**Copy Local Link…** in Quick Access or History creates a separate copy with a `file://` link. The default is a private link for 7 days. You can choose a public link or shorten its lifetime to 1 hour. Even public links need access to that path. Use **Manage Local Links…** to copy again or revoke. Direct file access can continue until [cleanup removes the copy](docs/sharing.md).

## Capture History

### Find a screenshot by what it says

Press **⌥⇧H** to browse capture history and **⌘F** to search. Use spaces or `AND` to require every keyword. Separate alternatives with `OR`. For example, `font AND missing OR error` finds items containing both “font” and “missing”, or items containing “error”. Each word can match a file name, captured window title, custom title, note, tag or any part of the indexed OCR text. Operators are case-insensitive and need spaces on both sides. Cards highlight the matching context, preferring OCR. Hover over a clipped snippet to read it.

**Text only** limits the expression to recognized text. Leave the query blank in this mode to see all images with text. Counts cover all filtered pages. Clearing the search keeps other filters. Results update as background OCR finishes.

**OCR search matches**  Click a screenshot thumbnail or focus it and press **Return**. The view scrolls to the first match. **Previous Match** and **Next Match** follow reading order and wrap at either end. **Match 3/12** means the third match in this screenshot. Choose **Open in Editor** to edit the capture, or close the view to return to the results.

Lumora estimates word positions from text boxes recognized on this Mac. Highlights leave the image and OCR index untouched. A metadata-only result opens normally. If coordinates are unavailable or the new reading disagrees with the saved text, Lumora opens the whole capture in the editor.

| Narrow the results | What to choose |
| --- | --- |
| Type and date | Screenshots, Recordings or Editable. Choose Today, This week (from Monday), This month, Last 7 days or Last 30 days. Dates use local time. |
| Favorites and tags | Combine **Favorites only** with a specific tag or **Untagged**. **Tag status** lets you compare tagged and untagged results. |
| OCR status | **Quick filter** offers All, Favorites, With OCR text and Without OCR text. Both OCR choices exclude recordings. **With OCR text** still allows matches in names, titles, notes and tags. |
| OCR length | Lumora trims surrounding whitespace and counts characters (Unicode scalar values). **Short text** covers 1–100 characters and **Long text** covers more than 100. The length filter keeps the search scope unchanged, and its **No text** option includes recordings. The separate **No text** checkbox limits results to screenshots and documents without indexed text and searches file names, titles, notes and tags. |

Counts for **Quick filter**, **Tag status** and **OCR length** cover every page and honor the other filters. For a weekly review, combine **This week** with **Long text** and choose **Saved Filters → Save Current Filters…**. Lumora saves the query and filters and recalculates the dates each time you apply them. You can rename or delete a saved filter, or use **Clear Filters** to reset the current view.

To revise a preset, adjust the search, tag and date range, then choose **Saved Filters → Update Saved Filter…**. Pick a name and confirm. The new conditions persist across restarts and keep the same name and menu position. You can save or update a search with zero matches. **Saved Filters (0)** means you can create your first preset.

Use **Sort by** beside **Tag status** to switch from **Newest first** (the default) to **Oldest first** or **File name A–Z**. File names are compared without directories or case differences. Sorting applies across all pages and keeps filter counts and checked items intact. Checked file paths, Markdown, JSON, TSV and CSV lists, copied OCR text, Markdown exports and the file export queue follow the order shown when you click. Clearing or applying filters keeps the current sort order.

### Capture calendar

In Capture History (⌥⇧H), open the time menu (initially **All time**) and choose **Calendar…**. The Monday-first grid counts matching captures across every page in the current section or smart album. Stronger color indicates more matches. Use **Previous month**, **Next month** or **Current month** to navigate without changing the results.

Click a day to replace the time range with that full local date. Search, tags and other filters stay active. Only matching items stay checked. A day with 0 matches opens an empty view. Pick another date in **Calendar…** or choose **All time** to remove the date restriction. A dash marks a date unavailable in the local time zone. If the counts or filters change while the calendar is open, review the refreshed month and click again. Saved filters keep the chosen date and use the local time zone when reopened.

### Smart Albums

In Capture History (⌥⇧H), open **Smart Albums** beside **Sort by** and choose **New Smart Album…**. The menu reads **Smart Albums (0)** until you create your first album. Enter a unique **Album name** of 1–64 characters and at least one condition. Names that differ only in case count as duplicates.

For example, enter `receipt OR invoice` in **OCR keywords**, `Travel` in **Exact tag**, `2026-04-01` in **From (UTC)** and `2026-04-30` in **Through (UTC)**. The preview counts April captures tagged exactly `Travel` whose indexed OCR contains either word. Choose **Save** even if the count is zero to collect future matches.

All filled conditions must match. OCR ignores case, searches only recognized text and supports spaces, AND and OR. Fixed dates include both endpoints in UTC. Leave either date blank for an open range. Counts cover all pages of the current section, with the archive counted separately. New captures, OCR results and tag edits update membership automatically. Renaming a tag leaves the literal album rule unchanged.

Choose a numbered album to open it. Its name and count appear in the menu. Use that menu for **Edit Smart Album…**, **Delete Smart Album…** or **Leave Smart Album**. Deleting an album keeps all captures. Opening an album resets previous filters and checks. Temporary filters narrow the grid while the album count stays visible. **Clear Filters**, applying a saved filter or switching sections leaves the album.

Lumora stores rules for up to 64 albums in `smart-albums.json` beside the history index. If another window has saved changes, choose **Reload Smart Albums** before editing again. If the file is unreadable, check it and reload. Lumora leaves the file untouched.

### Copy text or export files

| What you need | Action |
| --- | --- |
| Plain text from one image | Click **Copy Text** on a screenshot or standalone document, or focus it and press **⌘⇧C**. The index stores up to 20,000 characters per item. If text is missing or may be truncated, Lumora runs OCR again. |
| Plain text from all results | Click **Copy Results Text** in the overview. It copies the indexed text of all filtered pages in display order, separated by blank lines. No selection is needed. Recordings and unavailable text are skipped. If no text is available, the clipboard stays unchanged. |
| Checked items with metadata | The selection bar counts checked items across all pages. **Copy Checked OCR List** copies only those items in display order as Markdown, with file names, UTC times, tags, favorite status and indexed text. Recordings and items without text get distinct placeholders. At zero, Lumora prompts you to check an item and leaves the clipboard unchanged. |
| Checked items as JSON | **Copy Checked Items as JSON** builds an array from checked items on all pages, in display order. Each object has `file_name` (no directory), `created_at_utc` (ISO 8601), `tags` (array), `favorite` (boolean) and `ocr_summary`. The summary collapses whitespace to a single space and uses at most 160 characters, including `…` when shortened. Recordings, missing text and replaced files get `null` for the summary. Lumora shows the number copied. If nothing is checked, it prompts you and leaves the clipboard unchanged. If you copy something else before the JSON is ready, Lumora keeps the newer clipboard contents. |
| Checked items as TSV | **Copy Checked Items as TSV** copies a tab-separated table with a header row and one row per checked item across all filtered pages, in display order. The columns are `file_name` (no directory), `created_at_utc` (ISO 8601), `tags` (JSON array), `favorite` (boolean) and `ocr_text` (full indexed text). Recordings, missing text and replaced files leave the last cell empty. File names and OCR text use JSON string escapes without enclosing quotes. Backslashes, double quotes, tabs, carriage returns and line feeds become `\\`, `\"`, `\t`, `\r` and `\n` so each item stays on one line. Lumora shows the number copied. If nothing is checked or no items match, it explains why and leaves the clipboard unchanged. A newer copy takes precedence. |
| Checked items as CSV | **Copy Checked Items as CSV** copies checked items across all filtered pages in display order. The header is `file_name` (no directory), `created_at_utc` (ISO 8601), `tags` (JSON array), `favorite` (boolean) and `ocr_text` (full indexed text). Recordings, missing text and replaced files leave the last cell empty. CSV quotes cells containing commas, double quotes or line breaks and doubles embedded quotes. A leading apostrophe protects file names and text starting with `=`, `+`, `-` or `@` (including fullwidth forms and symbols after whitespace), a tab or a line break. Lumora shows the number copied. If nothing is checked or no items match, it explains why and leaves the clipboard unchanged. A newer copy takes precedence. |
| File paths of checked items | In the history overview, **Copy Checked File Paths** copies the full paths of checked items that match the current filters across all pages, in the order shown when you click. Each path occupies one line, with no header. Backslashes, tabs, carriage returns and line feeds become `\\`, `\t`, `\r` and `\n`. Other control characters and Unicode line separators use escapes such as `\u2028`. If nothing is checked or no items match, Lumora explains why and leaves the clipboard unchanged. |
| Selected text or names | **Copy OCR** copies indexed screenshot text in display order, skipping images without text. **Copy List** groups file names by favorite status. |
| Save checked items to a file | In the history overview, choose **Export Checked Items as Markdown…**, **Export Checked Items as TSV…**, **Export Checked Items as CSV…** or **Export Checked Items as JSON…**, then choose a name and location. Each file uses UTF-8 and the same fields as its matching copy command. The `.md` file contains file names, UTC times, tags, favorite status, indexed OCR text and placeholders for unavailable text. The `.tsv` file keeps the header and full `ocr_text`, escaping tabs and line breaks. The `.csv` file keeps the header, full `ocr_text` and formula protection. The `.json` file keeps `ocr_summary` (up to 160 characters or `null`). |
| Export order and count | Lumora saves checked items across all filtered pages in the order shown when you click. Each path counts once. Files with the same name in different folders count separately. The count appears only after the file is written and excludes a table header. If nothing is checked or no items match, Lumora explains why without opening a save dialog or writing a file. Cancelling also leaves files untouched. Export leaves the clipboard unchanged. |
| OCR Markdown file | **Export OCR Markdown…** saves checked items with UTC times and, when available, the source app and window title. **Select All** includes every filtered page. Missing text and text from replaced files are marked as skipped. Repeated clicks are disabled while saving. |
| All filtered results | **Copy OCR List** copies local dates, file names and indexed text from every page as Markdown. No selection is needed. It marks missing text and requires at least one result with text. **Copy Summary** compares totals, favorites, OCR coverage and distinct tags for the current section before and after filtering in Markdown. |
| Original media files | Select screenshots or recordings and choose **Export…**. The [export queue](docs/export-queue.md#english) copies the files and writes `Lumora Export.json` with final names, capture times, tags and indexed OCR. Editable documents and sidecar files stay behind. Retry failures from **Export Queue…**. |

### Batch watermark

In Capture History (⌥⇧H), check up to 64 PNG screenshots across pages. Choose **Organize… → Batch Watermark…**. Enter a single line of up to 120 characters, choose one of nine positions, then set opacity (1–100%), font size (6–256 px) and margin (0–4096 px).

**Preview and Review** shows the first matching screenshot and each file’s status. Use **Edit Watermark** to adjust the settings. Choose **Create Copies…** and a destination folder to save the matches as new PNGs in History. Originals stay intact. Each result lists its source and either the new filename or the reason it failed.

The preview lists the top-left pixel of the watermark as x and y, measured from the top left of each screenshot. Centering ignores the margin on that axis. If no image fits, reduce the font size or margin. A failed file does not block the others. For example, a copy of `demo.png` is named `demo-wm-1.png`. If that name is taken, Lumora tries the next number.

### Compare screenshots

In Capture History (⌥⇧H), check 2–9 PNG screenshots across any pages and choose **Organize… → Compare Screenshots…**. Choose **Grid**, **Horizontal** or **Vertical**, set the gap in pixels and enter a background color such as `#FFFFFF`. For each cell, choose **Filename**, **Custom** or **No title**. The live preview shows the output dimensions and any shortened titles.

Choose **Export PNG…** and a new filename. The comparison appears in History alongside the originals. If a file is missing, replaced or unverifiable, Lumora lists its position and name and stops the export. Check those files and refresh History before retrying.

### Color picker and palettes

Check one PNG screenshot and choose **Organize… → Color Picker & Palettes…**. Click or drag on the image, then use the arrow keys to move one pixel at a time. The center of the 9 × 9 grid shows the sampled pixel. Transparent areas use a white background. Choose **Copy HEX**, **Copy RGB** or **Copy HSL**.

Choose **New palette…** to save the current color under a palette name. Pick another pixel and click **Add color**. To edit a saved color, select it, pick a new pixel and choose **Replace selected**. **Remove color** removes only that swatch. **Rename…** and **Delete palette…** act on the entire palette. Palettes reopen from local storage.

For a WCAG check, pick a color or choose a saved swatch and click **Use as text**. Repeat with **Use as background**, or type two HEX values directly. **Check contrast** shows the ratio and separate ratings for normal and large text. See the [History guide](docs/history-keyboard.md#english) for thresholds and limits.

### Stitch screenshots

Check 2–64 PNG screenshots and choose **Organize… → Stitch Screenshots…**. The order follows the filtered list across pages. Choose a screenshot and its destination, then click **Move**. Images stay centered at their original size. Set the gap to 0–4096 pixels and the background to `#RRGGBB` (defaults are 0 and `#FFFFFF`).

Choose **Review Overlaps**. Suggestions compare exact rows along the edges of neighboring images of equal width. Enter the number of pixels to remove from the top of each subsequent image. Leaving 0 keeps the entire image. Choose **Export PNG…** and a new filename. The stitched PNG appears in History and the sources stay unchanged.

### Batch redaction

In the main list, check 1–32 PNG screenshots and choose **Organize… → Batch Redact…**. Turn **Phone numbers**, **Email addresses**, **ID card numbers** and **Bank card numbers** on or off independently. ID matching accepts 15- or 18-character patterns even if the checksum fails. Card matching checks the issuer prefix, length and Luhn checksum. A nearby order or tracking label can suppress a card match. You can also enter comma-separated keywords (case-insensitive) or a case-sensitive regular expression such as `REF-\d+`. Matching runs locally on fresh OCR. The regex supports character classes, anchors, repetition and `|`, without groups or empty matches.

Choose **Preview Matches**. Black masks cover matching OCR blocks. Uncheck individual regions or entire images. Drag to add a mask even if OCR found nothing, or enter up to 64 rectangles per image as `x,y,width,height` in pixels from the top left, separated by semicolons. For example, `10,20,80,30` covers 80 × 30 pixels starting 10 pixels from the left and 20 from the top. To remove a manual mask, delete its coordinates.

Choose **Refresh Preview** and inspect the black areas. Invalid coordinates leave the last valid preview in place and block saving. Choose **Apply Redactions** and a parent folder. If you changed a mask since the last preview, review it again before confirming. Images without active masks are skipped. Lumora adds numbered PNG copies with solid black masks to History and saves them in a new **Lumora Redacted** folder. OCR can miss text. Check each copy before sharing.

The original files and editable documents remain in their original locations. The original entries stay in History by default. If you select **Archive originals after saving copies**, only processed entries move to the archive. To restore them, choose **Organize… → View Archive**, check the originals and choose **Archive → Restore Checked to History**. Restoring keeps the masked copies.

### Review OCR words

In Capture History (⌥⇧H), finish your search, check one screenshot with indexed text and choose **Organize… → Review OCR Words…**. Lumora flags damaged characters and possible mix-ups such as `he11o` or `2OO1`. It also checks the image locally with Vision. When the reading exactly matches the indexed text, words in text runs with confidence below 80% join the queue. The score applies to the whole run. If scores are unavailable or the text differs, character checks still work.

1. Follow the progress count and check the highlighted word in context. Each occurrence appears once even if both checks flag it. Repeated words at different positions can be corrected independently.
2. Choose **Confirm** to keep the word, or edit it first to correct it. Use one nonblank line of up to 256 characters. **Ignore** counts this occurrence as skipped. **Accept Remaining** keeps the current and following words unchanged.
3. If you made corrections, compare the before and after text and choose **Apply OCR Changes**. This updates `history.json` and refreshes search. The image stays untouched. Cancelling discards the review. Confirmations and skips last only for this review.

The result must fit within 20,000 characters. A changed source or conflicting index blocks the save. **Organize… → Undo Last OCR Replacement** reverses the most recent successful review or find-and-replace edit in this app session. [繁體中文操作指南](docs/history-keyboard.md#繁體中文)

### Translate OCR text offline

In Capture History (⌥⇧H), check one screenshot with indexed OCR text and choose **Organize… → Translate OCR Text…**. The panel pairs each original line with its translation, including blank lines. **Switch Direction** translates the original again from English to Chinese or Chinese to English. The offline notice means Lumora uses only its local dictionary and rules. Unknown words remain in the text. No text is uploaded.

- **Copy** copies one translation and returns to that row. **Copy All Translations** copies the translated lines across every page, preserving blank lines. At the 20,000-character index limit the panel warns that the source may be incomplete.
- Open **Glossary…** and enter one pair per line, such as `Save = 存档`. Always put English first. Each term must be unique in its column. Up to 128 pairs of 96 characters per term override the dictionary in both directions.
- **Save** keeps the glossary on this Mac for later comparisons. Clear it and save to reset. If local storage is unavailable, the panel explains that **Apply** lasts only for this session. The screenshot and indexed OCR text stay unchanged.

[繁體中文操作指南](docs/history-keyboard.md#繁體中文)

### Extract an OCR table

In Capture History (⌥⇧H), check one screenshot and choose **Organize… → Extract OCR Table…**. Lumora looks for tabs or columns separated by at least two spaces of visual width. If spacing was lost, it can check the positions of text runs locally with Vision. A new reading must match the stored excerpt. An explicitly blank OCR entry stays blank.

In **Review OCR table**, scroll across the grid and click any cell to correct it. Under **Copy format**, keep the default **TSV (spreadsheet)** or select **Markdown table** or **CSV (comma-separated)**. Choose **Copy Table** to put the edited grid on the clipboard. Cancel to leave the clipboard unchanged. Markdown uses the first row as the header. TSV and CSV prefix potential formulas with an apostrophe. TSV also protects leading double quotes. CSV quotes fields containing commas, quotes or line breaks. Edits apply only to this copy.

The preview picks the block with the most multi-column rows, taking the first in a tie. A table needs at least two rows with aligned columns. Repeating positions can reveal columns even when every row has gaps. A merged label goes in the leftmost covered cell. Skipped columns stay blank and editable. For example, a row with an item and a price but no quantity copies as `Tea,,4.50` in CSV. Filling in the quantity updates all three formats without changing the indexed OCR text. If no table qualifies or the grid exceeds 1,024 cells, Lumora explains why and leaves the clipboard unchanged. To isolate one table, capture just that area.

### Screenshot Metadata Inspector

Check one PNG in Capture History and choose **Organize… → Screenshot Metadata Inspector…**. Review the source app, window, capture time (UTC), pixel dimensions and embedded data. Compare the byte counts before choosing **Export Stripped Copy…** or **Export Exact Copy…**.

The stripped copy removes text, EXIF, resolution, color profiles and other optional PNG data. It preserves pixel samples and transparency. Colors may look different without a profile. Visible text remains. The exact copy preserves every byte. Choose a new PNG name. Neither option adds library fields or changes the source or history index.

Use a static PNG. A missing or mismatched source appears as **Not recorded**. The inspector counts embedded text and EXIF blocks without displaying their contents. Choose a destination with no existing file or matching .lumora document.

### Screenshot Library Audit

In Capture History, choose **Organize… → Screenshot Library Audit…**. The report covers all unarchived screenshots, even those hidden by filters. A screenshot can appear in several groups.

- **Broken references** shows missing files and document links. Remove a missing entry only when both files are absent, or clear a missing document link while keeping its PNG. Uncertain references are read-only.
- **Untagged screenshots** lists screenshots with no tags. Enter a tag when reviewing the action.
- **Exact duplicates** counts byte-identical PNG groups and extra copies. Review the retained copy before archiving another. Favorites take priority, followed by tagged screenshots and then the newest capture.
- **Large files** lists PNGs of **10 MiB or more** and their combined size. Archiving hides an item from the active library and leaves the file in place. Favorites and retained copies are protected from archiving.

Check findings across groups and pages, then choose **Review Queue…**. Choose **Apply This Action** or **Skip** for each item. Two archive requests for the same screenshot run once. **Stop Queue** discards pending actions. Each completed action is saved separately. Use **Organize… → Undo Last Audit Action…** and confirm **Undo Action** to reverse one step at a time during this session.

[Metadata and audit QA](docs/inbox-metadata-qa.md#english)

### Screenshot Inbox

Open Capture History (⌥⇧H) and choose **Organize… → Screenshot Inbox…**. No selection is needed. The inbox looks across the library, even when a search hides some captures. It shows the newest screenshots first and excludes archived items and anything already starred, tagged or assigned to a project.

Press **P** for **Add to Project…**, **T** for **Add Tag…**, **F** for **Favorite**, **A** for **Archive**, **S** for **Skip** or **U** for **Undo Last Step**. Type a new project name to create it when you save. Each choice advances one screenshot. The counters show how many you sorted, skipped and still have to review.

Choose **Save** after sorting one or more screenshots, even partway through. Skipped and unreviewed screenshots return next time. Undo works through the final review screen, until you save. Archiving leaves the original file in place.

[Keyboard guide](docs/history-keyboard.md#english) · [Inbox QA](docs/inbox-metadata-qa.md) · [繁體中文操作指南](docs/history-keyboard.md#繁體中文)

### Project workspace

In Capture History (⌥⇧H), check screenshots with **Space**, then choose **Organize… → Project Workspace…**. Choose **New Project…** or pick an existing project. **Add Checked Screenshots** and **Remove Checked Screenshots** act on that project only. Choose **Save** to apply all changes. You can also create an empty project.

One screenshot can belong to several projects without duplicating files. Each project lists all its screenshots newest first with a count and total size, even when History is filtered. **Pin** moves an active project to the top. **Rename…** keeps its members. **Archive** makes membership read-only until **Unarchive**. **Delete Project…** keeps the screenshots and their other projects.

### OCR extraction workbench

In Capture History (⌥⇧H), check one screenshot with indexed text and choose **Organize… → OCR Extraction Workbench…**. The workbench groups links, email addresses, dates, amounts, code blocks and table rows. A fenced snippet keeps its indentation. Adjacent lines with matching columns can form a table. Check the results, especially when OCR has lost spacing.

Use **Copy** beside any result to stay on that row, or **Copy All** for the values in group order. **Save to Note** appends the groups with headings to the screenshot’s existing note. Repeating the same save skips an identical block. Reopen the screenshot and choose **Organize… → Edit Title and Note…** in history to review it. The original OCR stays intact. The workbench accepts up to 20,000 characters and 512 results.

### Extract OCR entities

In Capture History (⌥⇧H), check captures across pages and choose **Organize… → Extract OCR Entities…**. Lumora scans indexed OCR locally for HTTP(S) and www links, email addresses, year-first dates such as `2024-02-29` or `2024年2月29日`, and currency amounts such as `$12.50`, `CNY 100` or `30元`. Recordings and blank OCR are skipped. Recognition uses patterns and can miss values or include false matches.

In **Review OCR entities**, check the source number, file name, type and value. Uncheck false matches. A value appears once per capture, so you can exclude it from one capture and keep it for another.

**Copy Selected** copies the original values in display order, one per line. **Append to Notes** adds each value to its own capture’s note and skips lines already present. Existing notes, OCR and media stay intact. Choose **Cancel** or uncheck every value to leave the clipboard and notes unchanged.

Each review supports up to 512 entities and 4 MiB of OCR text. If the batch is too large, check fewer captures. If a source or index changes before the notes are saved, review again. Notes are saved together in `history.json`.

### Find and replace checked OCR text

In Capture History (⌥⇧H), check items across any number of pages and choose **Organize… → Find and Replace Checked OCR…**. Enter the exact text in **Find** and the correction in **Replace**. Matching is case-sensitive and literal. For example, searching for `0CR` and replacing it with `OCR` changes every occurrence. Leave **Replace** empty to delete matches.

Choose **Preview OCR Changes** and scroll through the checked items in display order. Each row shows the path and match count. For matches, compare **Before** and **After**. The preview marks nonmatches, recordings and items without indexed text. If nothing matches, you can only cancel.

**Apply OCR Changes** saves the reviewed text in `history.json`. Searches and smart albums update automatically. Original images and documents stay unchanged. The separate OCR correction rules in Settings apply only when copying text.

Choose **Organize… → Undo Last OCR Replacement** to review and reverse the last successful OCR edit during this app session, including a word review, even if the edited items have disappeared from the current filter. A conflicting row, changed source or divergent index blocks the whole batch in either direction. Canceling or a failed save preserves the last undo. Each input accepts a single line of up to 256 characters. Results over 20,000 characters per item or a preview over 4 MiB are rejected without truncation.

### Rename checked screenshots

Check screenshots across filtered pages and choose **Organize… → Rename Checked Screenshots…**. Enter a name without an extension, such as `Trip-{date}-{tag}-{seq}`. The date is UTC. Tags are joined with hyphens, with `untagged` for an empty set. Numbering starts at 1 in display order. Recordings and standalone documents are skipped.

Choose **Preview screenshot renames** and review the old and new paths, including linked `.lumora` documents. Duplicate or occupied names block the batch. If a screenshot has no linked document, renaming it to `notes.png` also checks for an unrelated `notes.lumora`. The same check applies when undoing a rename. Cancel and adjust the template or selection, then choose **Rename** when the preview is clear. To reverse the most recent successful batch in this app session, choose **Organize… → Undo Last Rename**, review the paths and confirm. A changed source or occupied destination stops the operation.

### Check history integrity

Choose **Organize… → Check History Integrity…** even with no items checked. The read-only report compares the full index, including the archive, with files on disk and checks the save folder for unindexed Lumora files. Review missing files, orphan rows, unindexed files and metadata problems. A clean report or one with only report-only findings has no repair button.

Choose **Repair Safe Items**, check the proposed index changes and confirm with **Repair Safe Items** again, or cancel. Repairs can clear missing document links, refresh metadata or remove rows whose files are gone. Removing a row discards its tags and notes. A replaced image loses its old cached OCR. Repairs never move or delete media. If the index or a repair target changes, run the check again.

### Library statistics

Open **Organize… → Library Statistics…** in Capture History or **Archive → Library Statistics…** in the archive. This read-only panel includes both sections, regardless of filters and checked items. It shows the total number of screenshots and a monthly breakdown in local time. OCR coverage is the percentage of screenshots with nonblank text in the index. It can include older text whose source can no longer be verified for export.

Scroll through the ten most used tags and monthly counts, newest month first. Tag, favorite and archive counts include recordings and standalone documents. An empty library shows a message. If there are no screenshots, the panel still shows library totals and tags. Choose **Close** to return.

### Archive older or tagged items

In Capture History, choose **Organize… → Auto-Archive Rules…**. Enter a positive number of days, one exact case-sensitive tag, or both. A capture qualifies when it is strictly older than that many 24-hour days **or** has that tag. Favorites never qualify, even when they match both conditions.

Choose **Review Rules…** to see how many items would move and how many matching favorites are protected. **Save Rules and Archive** applies the preview to the whole main list, including filtered-out items. **Save Rules Only** saves the settings without moving anything. Clear both fields and save to turn checks off. Each time you open History, Lumora checks saved rules and asks for confirmation if there are matches. Cancel leaves items in place.

**Organize… → View Archive** opens a separate searchable list. Check items across pages and choose **Archive → Restore Checked to History**, then **Archive → Back to History**. Switching lists clears filters and checks. The files stay in place. Restored items can appear in the next preview if they still qualify. A changed selection of eligible items, including a new favorite, requires a new review.

### Back up and restore history

Choose **Organize… → Back Up History…** to save the entire library in one `.lumorabackup` file, even when a filter hides some items. It contains the index, screenshots, editable documents, recordings and available recording sidecars (events, steps, tutorial images and transcripts). It includes archived items, archive rules, original paths, OCR, titles, notes, tags, favorites and per-item annotation templates. Keep the unencrypted file private. An empty library or a missing required file stops the backup.

Choose **Organize… → Restore History…** even in an empty library. Check the counts before continuing. **Merge** skips matching original file or document paths and keeps local edits and archive rules. **Replace…** asks again before replacing the entire index, including local metadata and archive rules. Lumora copies restored files into separate subfolders of a new `Lumora Restore N` folder in your save location. Existing files stay on disk and a later scan may list them again. If copying, verification or saving fails, Lumora keeps the old index and removes its new copies. A warning identifies incomplete cleanup.

### Export OCR notes by tag

Choose **Organize… → Export OCR Notes by Tag…** or **Archive → Export OCR Notes by Tag…**. Select one or more tags, then click **Preview OCR Notes…**. Lumora matches screenshots with any selected tag across the library, including archived screenshots, regardless of filters and checked items. The preview shows matched, usable and skipped counts. A screenshot counts once in the total and appears in each selected group it matches.

Check the matched and skipped counts for each tag, then choose **Confirm Export…**. Select a destination and click **Export**. Open `index.md` in the new `Lumora OCR` folder to find one Markdown note per tag. Each entry includes the saved title (or file name), UTC capture time and full indexed OCR text. Blank text, missing or replaced files and older records without a verifiable source get a skip marker. If all matches are skipped, the preview explains why and no folder is created. Choose **Cancel** before exporting to leave the destination untouched.

Numbered files keep similar tag names separate. An existing folder is preserved by creating `Lumora OCR (2)` and so on. Screenshots with the same file name in different folders can be exported. If multiple history entries share a matched screenshot’s full path, even across the archive and main list, refresh history before exporting. If a source changes after preview, review the export again. A failed write rolls back the files created by this export and warns if cleanup is incomplete.

### Export a screenshot package

Check screenshots across filtered pages, choose **Organize… → Export Screenshot Package…** and select a destination. Lumora creates a new `Lumora` folder. Existing names get a number such as `Lumora (2)` or `Capture (2).png`. Nothing is overwritten. The panel shows how many recordings and documents will be skipped. An empty selection or a selection without screenshots shows a message before the panel opens.

Each PNG has a UTF-8 `.txt` file with its full indexed OCR text, empty if no text is available. In click-time display order, `manifest.json` lists the final relative names (`file_name`, `text_file`), capture time (`created_at`, Unix seconds), display title (`title`), `note` and `ocr_text`. Review notes and OCR before sharing. If a source changes or a write fails, Lumora stops and attempts to remove only the files it just created.

### Similar screenshot cleanup

Choose **Organize… → Similar Screenshot Cleanup…** to review all unarchived screenshots, including those outside the current filter. Lumora checks image hashes and OCR text locally. It uses stricter image matching when text is sparse. Compare the thumbnails and choose a favorite, the sharpest image, the newest capture or a specific row to keep. Favorites and tagged screenshots always stay in history.

Check the other screenshots to move. Choose **Include Checked** or **Skip Group**, then review all paths before confirming **Move to Trash**. Paired editable documents move with their images. Use **Undo Moves** immediately, or choose **Organize… → Undo Last Screenshot Cleanup…** and **Restore Batch** before quitting or completing another cleanup. Undo restores the files and history details together. If a destination is occupied, move the conflicting file aside and retry. Finder’s Trash also supports manual recovery.

### Group similar screenshots

Open Capture History (⌥⇧H) and choose **Organize… → Group Similar Screenshots…**. This scans all unarchived screenshots, including those outside the current filter. No selection or OCR is required. Lumora compares thumbnails locally using dHash and aHash. The percentage shows the lowest pairwise hash similarity in a group. Even a 100% match can hide small differences.

1. Review the thumbnails, file paths and notes. The default keeper is the newest favorite if present, otherwise the newest screenshot. You can choose the largest PNG by file size or select a numbered screenshot.
2. Check only the screenshots to remove. Every box starts empty. The keeper, favorites and tagged screenshots are protected. Choose **Include Checked** or **Skip Group**. Cancelling discards the pending batch.
3. Review the final paths, including linked `.lumora` files, before choosing **Move to Trash**. Changed files may be skipped. The result window offers **Undo Moves** with a count for complete moves whose Trash paths the system returned. Undo also restores history details and skips occupied destinations.

After closing the result window, use **Put Back** in the Finder Trash for files still there. Restore both the PNG and its editable document. Finder restores files only. For byte-identical PNGs or matches based on OCR, use the separate **Find Duplicates…** button.

### Organize and clean up

Choose **Organize… → Auto-Tag Rules…** to save up to 32 local rules. Set one or more conditions on indexed OCR text, the captured window title or tag status. A rule adds one tag when all its conditions match. Text matches are literal and case-insensitive. Each text condition accepts up to 128 characters and the tag accepts up to 64. Lumora stores the rules in `history-tag-rules.json` beside the history index.

Choose **Preview All Rules…** to review every matching unarchived screenshot, even outside the current filters. The preview combines missing tags from all matching rules. Uncheck a screenshot to skip it. Favorites are locked and tagged items require individual opt-in. Review the final list and choose **Apply Tags**. **Organize… → Undo Last Auto-Tag Batch…** restores the last successful batch in this session. A conflict leaves the whole batch unchanged.

Check one window screenshot and choose **Organize… → Window Timeline…**. **Same Window** matches the saved app and window title. **Same App** includes other titles from that app. Choose a pair or use **Previous Pair** and **Next Pair** to compare consecutive screenshots in the current section, including filtered-out captures. Deleted OCR lines have a red − and added lines a green +. If either side lacks text, the view explains the gap. Choose **Open Earlier** or **Open Later** to open either capture in the editor.

[History guide](docs/history-keyboard.md#english) · [繁體中文操作指南](docs/history-keyboard.md#繁體中文)

Star individual captures as you browse, check items across pages, or use **Select All** for every filtered match. Suppose two of four checked items already have stars.

- **Unfavorite Checked (2)** in the summary bar removes just those two stars. It includes checked items on every page that still match the filters when you click. The other two stay unstarred.
- **Favorite Selected (2)** in the selection bar adds the two missing stars. Once all four are starred, **Unfavorite Selected (4)** removes all four stars.

After saving, Lumora reports how many items actually changed and refreshes the summary and filter counts. Removed items leave the **Favorites** and **Favorites only** views. If a previous click already made the change, the latest result shows **Favorites unchanged** and a count of **0**. If you change Favorites again or close the window, earlier saves won't trigger late notifications.

**Unfavorite Checked (0)** explains whether no items match the filters, nothing is checked, or none of the checked items are favorites. It leaves Favorites unchanged in all three cases. **Favorite Selected (0)** also prompts you to check an item. When there are no results, the selection bar hides and the summary bar stays available.

Check one item and choose **Organize… → Edit Title and Note…**. The title appears on the tile and the note appears below it. Both are saved in the local history index and searchable alongside the original file name. Clear the note and save to remove it. Clear the title to display the file name again. Editing these fields leaves the file and its OCR text unchanged.

Use **Organize…** to change which items are checked across all filtered pages. **Invert Selection** swaps checked and unchecked items. **Check Untagged Only** replaces the selection with untagged results, keeping your current checks if none qualify.

**Clear Tags on Checked Items…** previews the number of tagged captures. Confirm to clear their tags in one save. Files, favorites and unchecked captures stay intact. Lumora skips captures whose identity or tags changed after the preview and reports how many items changed.

To tag checked items across all pages of the current results, enter a case-sensitive tag or choose one and click **Add Tag**. Lumora skips items that already have the tag, reports how many items changed, and refreshes the tag filter, counts and overview. If nothing matches, nothing is checked, the tag is blank or all checked items already have it, Lumora explains why and saves nothing.

To remove or replace a tag, enter or choose its exact, case-sensitive name. If an imported tag starts or ends with spaces, choose it from the list to match those spaces exactly. **Remove Tag** removes just that tag. **Replace Tag…** lets you type a new name or choose an existing one. If an item already has both tags, it keeps the destination tag. Other tags stay intact.

Both actions use checked items across all pages of the current results, in display order. Lumora skips items without the source tag, reports how many items actually changed on disk, and refreshes the tag filter, counts and overview. If nothing matches, nothing is checked, the tag is blank or none of the checked items have it, Lumora explains why and saves nothing.

You can also move checked items to the Trash after confirmation. The tag menu’s rename, merge and delete commands affect the **entire library**, including hidden results. Saved filters and archive rules keep the original tag name.

- **Find Duplicates…** scans unarchived history. Lumora checks same-size PNGs by content hash and verifies matching bytes. Similar images need identical pixel dimensions, file sizes within 5% and at least 90% OCR text similarity. Review each group, use **Keep Newest** or pick a numbered image, then choose **Use Choice**. You can also skip a group. Favorites and tagged images stay protected. Check the final list before confirming **Move to Trash**. Identical PNGs may have different editable documents. If only the PNG moves, the surviving document stays in history.
- **Settings → General → Keep history** defaults to **Keep everything**. Choose 30, 90 or 180 days to review older items. Favorites and tagged items are protected by default. **Preview Cleanup…** shows the count and size of eligible unarchived items, including associated files. Only confirmation moves files to the Trash.

## Annotation versions

For new screenshots, enable **Save to disk** and **Also save an editable .lumora document** in **Settings… → General**. You can also reopen an existing `.lumora` document with **Open…**. The editable document holds the original image and up to 32 versions, including the latest save. Large drawings can reach the 64 MiB header limit sooner.

1. In Capture History, focus a screenshot with an editable document and press **Return**. In the editor toolbar, click the clock next to Save, **Annotation Versions…**.
2. Pick a version and choose **Compare**. Newest saves appear first with a version number, UTC time, layer count, pen and highlighter stroke count, and a crop indicator when relevant. Older documents without a save time show **Earlier document**.
3. Compare **Original image** on the left with **Saved annotations** on the right. **Back to Versions** keeps your selection. **Restore Version** is available when the layers or crop differ. It replaces both in the editor and keeps the current beautify settings.
4. Press **⌘Z** to undo the entire restore or **⇧⌘Z** to redo it. **⌘S** saves a new version. Closing with unsaved document edits also saves. Comparing alone leaves the files unchanged.

[繁體中文操作指南](docs/history-keyboard.md#繁體中文)

## Review comments

In the editor toolbar, choose **Review Comments**. Click the original image to place a numbered pin, enter a comment and optionally add an author. Shift-click to place a pin over another one. Select a comment in the sidebar to highlight its pin and read the conversation. Use **Reply…**, **Resolve** or **Reopen**. Press **Esc** to return to editing.

Save with **⌘S**. For new captures, keep **Save to disk** and **Also save an editable .lumora document** enabled. Reopen the `.lumora` file to continue the review. Pins stay out of PNG and clipboard images. **Export Markdown…** saves a checklist with original-image coordinates, status, authors and replies. Check the text before sharing it.

[Project and review QA](docs/projects-review-qa.md) · [繁體中文操作指南](docs/history-keyboard.md#繁體中文)

## Annotation layers

In the editor toolbar, click **Annotation Layers…** beside the clock. The frontmost object appears first. Changes take effect immediately.

1. Use **Hide** or **Show** to control visibility in the editor, copies and exported images. **Hiding a redaction exposes the content underneath.** Check the image before sharing.
2. **Lock** protects a layer from canvas edits, renaming, moving and deletion. You can still change its visibility. Choose **Unlock** to edit it. Use ↑ or ↓ to move one position. **Rename…** accepts a single line of up to 64 characters. Clear the name to restore its default.
3. Check unlocked layers across pages, choose **Delete Checked…**, then confirm with **Delete Layers**. Press **⌘Z** once to undo the whole deletion. **Done** closes the list.
4. Press **⌘S** with editable document saving enabled. Reopening the `.lumora` document restores names, order, visibility and locks. **Annotation Versions…** shows hidden and locked counts when applicable. **Restore Version** brings back that version’s layers and crop.

### Align, distribute and snap

Check visible, unlocked layers across pages. Unchecked layers stay in place. If a checked layer is hidden, show it or uncheck it before arranging.

- Check at least two layers. **Align Left**, **Center Horiz.** and **Align Right** use the combined width. **Align Top**, **Center Vert.** and **Align Bottom** use the combined height.
- Check at least three layers. **Space Horiz.** or **Space Vert.** keeps the two end layers fixed and makes the gaps between edges equal, even for different sizes.
- **Snap Checked** moves one or more layers to the nearest grid points. It works with automatic snapping off. Close the list with **Done** and press **⌘Z** once to undo the last arrangement.

Each editor starts with **Grid Snap Off**. Click it to switch to **Grid Snap On ✓**. Set **Spacing…** to 1–512 document points (default 8). The grid starts at the top left of the uncropped image. Drawing and dragging snap to it. Freehand samples, cropping, alignment and distribution keep their exact coordinates. Changing the grid settings leaves existing layers in place.

[繁體中文操作指南](docs/history-keyboard.md#繁體中文)

## Annotation templates

<p align="center">
  <img src="assets/readme/feature-editor-en.jpg" width="48%" alt="Rectangle controls for opacity, translucent fill and dashed outlines.">
  <img src="assets/readme/feature-pin.svg" width="48%" alt="A pinned reference stays above another window while its size and opacity change.">
</p>

In History, check one screenshot or editable document and choose **Annotate with…**. Pick **Red Arrow**, **Blue Rounded Box** or **Yellow Highlighter** to prepare the next mark. Lumora opens the editable document when available. Existing annotations and your default template stay unchanged. Finish any active text edit, crop or drawing before switching presets.

To use the same style across filtered pages, check items and choose **Annotate with… → Apply Template to Checked Items…**. Pick a built-in preset or a saved personal template. With multiple items checked, picking a preset directly opens the same preview with that style selected. Select **Preview Each Item…** to compare each thumbnail’s current and proposed styles. Use **Next** and **Previous** to review up to eight items per page. Cancel on any page to discard the batch or choose **Apply to Checked Items** on the last page.

The results list shows each file and the totals for updated, unchanged and failed items. Missing or unreadable files, recordings and conflicting edits are skipped individually. History saves a copy of the style for each successful item. Reopen it from History to use the style for the next mark. Open editors, existing marks, original files and your default template stay unchanged. To remove an assignment, check the item and choose **Remove the assigned template** in the same preview.

To restore the last batch that changed styles in this session, choose **Annotate with… → Undo Last Template Batch…** and review the previous assignments. **Restore All Styles** also reverses a batch removal. It works with nothing checked. If a changed file or assignment conflicts, the whole batch stays as it is and the report identifies the problem.

For a guide with consistent callouts, open **Styles and Templates** in the editor using the sliders button. Start with **Red Arrow**, **Blue Rounded Box** or **Yellow Highlighter**. Adjust opacity, fill, line pattern or arrowheads where supported. **Beautify** adds a background, padding, rounded corners and a shadow.

An empty **Personal Templates** list shows **No personal templates yet**. If you see **No matching templates** or a message about the tool, pin or time filter, choose **Clear Filters** to show all saved styles. **Clear Search** only clears the name.

1. **Save a style.** Select an annotation or set up a drawing tool, then choose **Save New Template…**. You can save up to 8 personal templates. Names can contain up to 32 characters. If the name is taken, even with different capitalization, Lumora asks for another name and keeps the original. A template stores the tool, color, stroke width or text size, opacity and other relevant options. Click a saved template to use its tool and style for the next mark. Existing annotations and the default for new windows stay unchanged.
2. **Find it again.** Pin frequently used styles in **Personal Templates**. Finish any crop or text edit, then press **⌘F** in the editor to search by name. Search ignores case and surrounding whitespace. Combine the search with a tool and **Pinned Only**. Menus group templates by tool, with pinned entries first in each group. Choose **Original Order** (the default), **Name A-Z**, **Recently Used** or **Most Used**. Each manual use updates the timestamp and use count.

   Under **Last used**, choose **All**, **Today**, **Last 7 days** or **Earlier**. The counts reflect the current name, tool and pin filters. **Last 7 days** includes today and the six preceding local calendar days. **Earlier** covers uses before that period. Templates you’ve never used appear only under **All**. Switching to **All** keeps the other filters. Each editor remembers its own range and recalculates the dates when you reopen the menu.
3. **Start with a favorite.** Choose **Set Default Template…** and pick a template from the filtered list. The **Default** label marks the one that new editor windows will use, even after a restart. Opening a window leaves other windows, existing marks and usage counts unchanged. Renaming the template or replacing its style keeps it as the default. Choose **Clear Default Template** while it’s visible, or delete it, to start new windows with the arrow tool again.
4. **Make a variation.** Duplicate a template to get a numbered copy, then rename it or replace its style. Duplicates start unpinned with zero uses. You can unpin a template at any time. To remove a template, choose **Delete Template…**, select its name and confirm.
5. **Move styles between Macs.** In the editor, open **Styles and Templates → Personal Templates**. Choose **Export Templates…** to save every personal style in one JSON file, even with filters active. The default choice, pins, usage history and sort order stay local. Save a style first if the library is empty.

   Choose **Import Templates…** and select an exported JSON file. In **Review Template Import**, check the list and click **Import** if there are no conflicts. Names match regardless of case or surrounding spaces. For conflicts, choose **Skip Matching Names** or **Rename Matching Templates**. The preview shows the numbered names. Both options keep existing styles intact. Only choices that fit the eight-template limit are available. An empty file list, cancellation, invalid data, a changed library or a failed save leaves the local library untouched.

Lumora saves personal templates in `annotation-template.json` alongside the app settings. Saved styles and deletions persist across restarts.

## Screen recording

<p align="center">
  <img src="assets/readme/feature-recording.svg" width="48%" alt="A recording area with a countdown and stop control.">
  <img src="assets/readme/feature-subtitles-en.jpg" width="48%" alt="Subtitle preview with a timeline and SRT and VTT export controls.">
</p>

Press **⌥⇧R** to choose an area, window or display. Record H.264 or HEVC video in MP4 at 30 or 60 fps. Enable system audio or a microphone in **Settings → Recording** before starting if you need sound. Both are off by default. Grant Microphone permission to record your voice and Input Monitoring to display keystrokes.

- **Take a break.** Choose **Pause Recording**, then **Resume Recording…** and select the `.lumorarec` draft. Use the same pixel dimensions, codec and audio settings. **Save Interrupted Recording…** can recover playable segments. A crash can lose the unfinished part of the recording.
- **Share a clip.** Open **Trim / GIF…** from a recording card or History. Trimming a saved video creates a copy. Trimming a temporary recording replaces it in place.
- **Make a guide.** **Make Tutorial** turns the recording’s click log into illustrated steps. Edit them and export Markdown or a self-contained HTML page.
- **Add captions.** Open **Subtitles** to transcribe speech, review the summary and chapters, and preview edits. Export SRT or WebVTT, or burn captions into a separate video.

## Privacy and local files

**Before sharing**, review the exported PNG. In the editor, **Smart Redact** (**⌘⇧R**) uses on-device text and face detection. You can enable automatic redaction before copying or saving. Editable `.lumora` documents retain the original image and earlier annotations, which can reveal content hidden in the current export. Check exported tags and OCR text as well.

Lumora stores `settings.toml`, `history.json`, `smart-albums.json`, `Thumbnails/` and `annotation-template.json` under `~/Library/Application Support/Lumora/`. Deleting the history index loses favorites, tags and manual OCR edits. A `.lumorabackup` includes the indexed OCR text. Keep a separate copy of `smart-albums.json` to preserve album rules. Recordings can have click logs (`.events.json`) and transcripts (`.transcript.json`) alongside the video.

**AI Writing** (**⌘J** in the editor) is off by default. When enabled, writing tasks can send recognized text and annotations to the configured provider. Sending the screenshot requires opting in. The optional AI redaction check sends recognized text. Transcription defaults to on-device Apple Speech and requires Speech Recognition permission. Allowing Apple’s servers or choosing a cloud transcription provider can send audio off your Mac.

## Keyboard shortcuts

Change these [global defaults](crates/lumora-core/src/action.rs) in **Settings → Shortcuts**. **⌥** means Option, **⇧** Shift and **⌘** Command.

| Action | Shortcut | Action | Shortcut |
| --- | --- | --- | --- |
| Capture area | ⌥⇧4 | Capture fullscreen | ⌥⇧3 |
| Capture window | ⌥⇧5 | Capture text | ⌥⇧2 |
| Start or finish scrolling capture | ⌥⇧S | Start or stop recording | ⌥⇧R |
| Capture History | ⌥⇧H | Open captures folder | ⌥⇧O |

**In the capture overlay**, hold Space while dragging to move the selection or ⌥ to disable snapping. Arrow keys move a selection by 1 pt. Hold ⇧ for 10 pt steps or ⌥ to resize. **C** copies the color under the loupe in hex. Return confirms and Esc cancels.

**In History**, **⌘⇧F** focuses the first result. Use the arrows to browse, Space to toggle selection and Return to open. With a thumbnail focused, **⌘A** selects all matches and **⌘E** exports the selection. See [keyboard and VoiceOver support](docs/history-keyboard.md#english).

## Known limitations

- Screenshots can span displays. A recording area spanning displays is clipped to the display it covers most.
- Once scrolling begins, stitching stops at 20,000 pixels in height or after 12 consecutive frames fail to align. Lumora keeps the stitched portion.
- On-device transcription depends on language availability. Ad-hoc builds may need permissions again after a rebuild. See the [hardware verification notes](STATUS.md) for testing gaps.

## Project

[Architecture](ARCHITECTURE.md) · [Design](DESIGN.md) · [CI checks](docs/ci.md) · [Changelog](CHANGELOG.md) · [Roadmap](ROADMAP.md)

The illustrations use sample content. The [image renderer](scripts/render_readme.py) generates both covers and the close-ups of the editor and subtitle window.

## License

[MIT](LICENSE) © 2026 lyinet · [Third-party notices](THIRD_PARTY_NOTICES.md)
