<p align="center">
  <img src="assets/readme/cover-en.jpg" width="100%" alt="Lumora — Capture beautifully. A 1120 × 700 selection with resize handles and a pixel loupe on macOS.">
</p>

<p align="center">
  <b>English</b> · <a href="README.zh-CN.md">简体中文</a> &nbsp;|&nbsp;
  <a href="#features">Features</a> ·
  <a href="#keyboard-shortcuts">Shortcuts</a> ·
  <a href="#install">Install</a> ·
  <a href="#known-limitations">Known limitations</a> ·
  <a href="#architecture">Architecture</a> ·
  <a href="#roadmap">Roadmap</a>
</p>

**Lumora** is a native menu-bar app for screenshots and screen recordings on **macOS 14+**. Press <kbd>⌥</kbd> <kbd>⇧</kbd> <kbd>4</kbd> to capture an area, then drag the result into another app or open it for annotation.

**Early alpha** · [v0.7.0](CHANGELOG.md) is the latest prerelease. The [three-language interface](#language-support), [new annotation styles](#annotation-styles) and [release checks](#release-checks) below are in the current source tree.

## Features

These interface illustrations use sample content. The editor and subtitle views show details of larger windows.

<table>
  <tr>
    <td width="50%" valign="top">
      <img src="assets/readme/feature-area.svg" width="100%" alt="The blue highlight and pixel dimensions follow the window under the pointer.">
      <h3>Area and window capture</h3>
      <p>Drag on a frozen frame or click a highlighted window. The selection snaps to window and display edges. Use the loupe to pick a pixel or press <kbd>C</kbd> to copy its hex colour.</p>
    </td>
    <td width="50%" valign="top">
      <img src="assets/readme/feature-quick-access.svg" width="100%" alt="A screenshot moves from the Quick Access stack into a chat window.">
      <h3>Quick Access</h3>
      <p>Hover over a screenshot to copy, save, annotate, pin or delete it. Drag the card into another app. Up to three cards stack at the lower left and hide after six seconds by default.</p>
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <img src="assets/readme/feature-pin.svg" width="100%" alt="A pinned sunset stays above a code window as its size and opacity change.">
      <h3>Pin to screen</h3>
      <p>Drag a reference image to move it, scroll to zoom around the pointer and hold <kbd>⌥</kbd> while scrolling to change opacity. Double-click or press <kbd>Esc</kbd> to close.</p>
    </td>
    <td width="50%" valign="top">
      <img src="assets/readme/feature-recording.svg" width="100%" alt="A countdown inside a red dashed recording boundary gives way to a timer and stop control.">
      <h3>Screen recording</h3>
      <p>Record an area or a full display to H.264 or HEVC MP4 at 30 or 60 fps. Include system audio, a microphone, click ripples or a shortcut display. Recording controls stay out of the video.</p>
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <img src="assets/readme/feature-editor-en.jpg" width="100%" alt="Editor detail with the opacity slider, Translucent fill and Dashed line selected for a rectangle.">
      <h3>Annotation editor · current source</h3>
      <p>Point out a detail with an arrow, frame it with a translucent rectangle or highlight a phrase. The style bar controls opacity, fill, arrowheads and line patterns.</p>
    </td>
    <td width="50%" valign="top">
      <img src="assets/readme/feature-subtitles-en.jpg" width="100%" alt="Subtitles window with a caption on a video frame, a scrubber and SRT and VTT export buttons.">
      <h3>Subtitles and preview</h3>
      <p>Choose <b>Subtitles</b> on a recording card. Scrub the video or focus a transcript line to preview edits. Export SRT or WebVTT, or burn captions into a separate video.</p>
    </td>
  </tr>
</table>

### Annotation styles

In the current source, select an annotation or choose a drawing tool. Click the sliders button for **Styles and Templates**. The menu changes with the shape.

Under **Annotation Templates**, choose a red arrow, blue rounded box or yellow highlighter. On narrow windows, look under **…**. Choosing a template clears the selection and sets up your next annotation. Existing marks and undo history stay intact.

To reuse a style, select a colored annotation or set up a drawing tool with nothing selected. Under **Personal Templates**, choose **Save New Template…** and enter a unique name with at least one visible character and up to 32 characters in total. Click a name in the list to use that tool and style for your next mark. Finish cropping before using templates.

Open **Styles and Templates → Personal Templates** or, in a narrow window, **… → Personal Templates**. Both menus group templates by tool in toolbar order. For example, **Arrow (A)** comes before **Rectangle (R)**, even if you saved or pinned a rectangle first. A heading appears only when at least one template under it matches.

Enter any part of a name in **Search by name**. Results update as you type. Search ignores case and leading or trailing whitespace, so `  review  ` finds `Review` and `审阅` finds `设计审阅`. A blank search leaves the other filters in place.

The **Filter by Tool** menu below the search field starts on **All Tools**. It lists each tool in your personal library once, even if other filters hide its templates. Choose **Arrow (A)** and search for `Review` to see only arrow templates with that text in their names. Each group keeps its sort order, and usage counts stay with their templates. If you see **No matching templates for this tool**, click **Show All Tools** to keep the search and include every tool.

Choose **Pin “Review”** to mark `Review` as **Pinned** and keep it above unpinned templates for the same tool. Check **Pinned Only** to hide unpinned templates. You can still search by name and filter by tool. If you see **No matching pinned templates**, uncheck **Pinned Only** to include unpinned results without changing your search or tool.

With any filter active, **Showing 3 of 8** means three of your eight personal templates match across all visible groups. Headings do not count. The count updates as you filter, including when it drops to zero. Each window recalculates it when you reopen the menu.

Click **Clear Filters** beside the count to empty the search, return to **All Tools** and turn off **Pinned Only** in one step. The full list returns in its current sort order, and the count and button disappear. Other windows keep their filters. The button appears only when a filter is active, even if no templates match.

Under **Sort By**, choose **Original Order** (the default), **Name A-Z**, **Recently Used** or **Most Used**. The same choices appear under **…** in narrow windows. **Original Order** lists pinned templates in saved order, followed by unpinned templates in saved order. **Name A-Z** ignores case. **Recently Used** puts the most recently applied templates first and unused templates last. **Most Used** puts the highest counts first.

All four choices apply within each tool group after filtering. Pinned templates come first, and Lumora sorts the pinned and unpinned rows separately. Ties always keep their saved order, even when two templates with the same use count were last used at different times. Changing the sort leaves the result count and saved order unchanged. Lumora remembers your choice across restarts and imports.

If you see **No matching templates**, click **Clear Search** to remove just the name query. Filtering hides the check mark when the current template falls outside the results. Your drawing tool and style stay the same. Each editor window keeps its filters when you reopen the menu or switch sort order. If the last template for the selected tool is deleted or replaced, the menu returns to **All Tools** and keeps the other filters. Closing the window resets all three filters. Filters stay out of settings and template exports.

For keyboard access, press <kbd>⌘</kbd> <kbd>F</kbd> in the editor after finishing text entry or cropping. Enter part of a name, then press <kbd>Return</kbd> or choose **Show Templates** to open the filtered menu. Use the arrow keys to navigate. **Clear Search** keeps the tool and **Pinned Only** filters, and <kbd>Esc</kbd> cancels the dialog without changing the filter.

**Replace Template…**, **Rename Template…** and **Delete Template…** use the matching names in menu order. **Export Templates…** always includes the full library.

Each entry shows the tool, size, opacity and color. The size is the font size for text (15, 22 or 34 pt), the badge diameter for numbered steps, and the stroke width for other tools. Templates also remember the options for that tool, such as text background, arrowheads, fill, rounded corners and line pattern.

To rename a template, open **Personal Templates**. If only `Review` is visible, choose **Rename “Review”…** to edit its name directly. With multiple matches, choose **Rename Template…** and pick a name. Edit the prefilled name and click **Rename**, or press <kbd>Esc</kbd> to cancel.

Use a single line with at least one visible character and up to 32 characters after trimming. You can change just the capitalization of the current name. Lumora checks for duplicates across all personal templates, including those hidden by any filter. If another name matches regardless of case, Lumora shows that name so you can try again.

After saving, all open editors use the new name. With **Name A-Z**, the template moves to its new position within the same group. Its style, pinned status, use count and last-used time stay the same. Each window keeps its search, so choose **Clear Search** if the new name no longer matches.

You can keep **8 personal templates** in addition to the three built-ins. You can rename personal templates even when all eight slots are full. Built-in templates have fixed names. **Replace Template…** updates a saved style with the current one. **Delete Template…** frees a slot.

Under **Personal Templates**, choose **Duplicate “Review”** to make a copy of `Review`. The copy keeps the saved tool, style and tool options. It starts unpinned, with zero uses and no last-used time. The original and your current drawing settings stay unchanged.

The first copy is **Review (2)**. Duplicating either entry continues the series while the original exists. Lumora takes the first free number across the whole library, ignoring case and all filters. If `review (2)` already exists, even under a different tool, the next copy is **Review (3)**. Long names are shortened to fit 32 characters including the number, keeping visible text before it. If all eight slots are full, delete a template first.

Once saved, the copy is available in every open editor and after restart. Each window keeps its own filters. If the menu expires or the template is renamed, replaced or deleted before saving, Lumora makes no copy and prompts you in the window where you started. Reopen **Personal Templates** and choose the template again.

Choose **Unpin “Review”** to return the template to the unpinned rows for its tool. If **Pinned Only** is on, uncheck it to see the template again. Each time you successfully apply a personal template, Lumora adds one to its use count and records the time. The menu shows the count only after the first use. Pin state, use counts and last-used times are saved on this Mac and survive restarts.

Your previous single template appears as **My Template**. The first successful change updates the local file `annotation-template.json` beside your settings. It stores names, tools, appearance settings, pin state, use counts, last-used times and your sort preference. Images, annotation text and coordinates stay out of this file. Older files without a sort preference use **Original Order**. Missing pin and time fields default to unpinned and never used. A missing `use_count` defaults to zero, even if a last-used time is present.

Lumora loads the first eight valid entries in file order. It trims names and keeps the first valid match for each name regardless of case. It skips entries with invisible-only names, invalid styles or duplicate JSON fields, then continues with the next entry. Opening the editor leaves the file untouched. Your next successful edit saves the filtered list.

### Share personal templates as JSON

In **Personal Templates**, choose **Export Templates…** to save the whole library, including hidden entries. The indented JSON file has `"version": 1` and an `entries` list in saved order. Each entry contains a name and a template with the tool, style and tool options. Pins, use counts, last-used times and sort order stay on this Mac.

Choose **Import Templates…** to add templates in file order. Lumora also reads older unversioned exports. It checks each name (one line, 1–32 characters after trimming, with visible text), tool, style and options. It skips invalid entries and keeps going. Imported copies start unpinned, with zero uses and no last-used time. Your existing templates and sort order stay intact.

Names are checked across all tools, hidden entries and earlier imports in the same file, ignoring case. If `Review` and `review (2)` exist, importing `Review` adds **Review (3)**. Only the first valid entries that fit the eight slots are saved. The result reports how many were imported and skipped, with separate counts for invalid entries and valid entries over the limit.

If the menu expires or the library changes before saving, Lumora writes nothing and prompts only the window that started the import. Reopen **Personal Templates** and try again. A malformed file, unsupported version or failed save also leaves the local file unchanged.

| Control | Effect |
|---|---|
| Opacity | Adjust from 10% to 100%. On a narrow toolbar, choose 100%, 75%, 50% or 25% under **…**. Redactions stay opaque. |
| Fill | Choose no fill, solid or translucent for rectangles and ellipses. Click inside a filled shape to select it. |
| Arrowheads | Choose none, filled, open or both ends. Heads follow the tangent of a curved arrow. |
| Line | Apply solid, dashed or dotted strokes to lines, arrows, rectangles and ellipses. Dash patterns affect only the shaft of an arrow. |
| Highlighter | Multiply blending keeps dark text legible under the ink in the editor and on export. Existing highlights use the new blend when reopened. |

Each style adjustment is one undo step. By default Lumora saves an editable `.lumora` document beside the PNG with the original capture, annotations and framing. Reopen it to change the crop or use **Beautify** to adjust the background, padding, corners, shadow and aspect ratio.

> [!IMPORTANT]
> The current editor reads schema 1 and saves **schema 2** to retain the new styles. v0.7.0 and earlier cannot open schema 2. Keep a copy of older documents if you need to use both versions.

### Capture, search and redact

- **Scrolling capture** follows your scrolling. Press <kbd>⌥</kbd> <kbd>⇧</kbd> <kbd>S</kbd>, select the scrolling content, scroll slowly up or down and press <kbd>Enter</kbd> to finish. The stitcher accounts for fixed headers, footers and sidebars.
- **Capture Text** copies recognised text using Vision on your Mac. Recover a table as Markdown or CSV, restore indentation in code or make a checklist. Summaries and translation require AI Writing.
- **Smart Redact** (<kbd>⌘</kbd> <kbd>⇧</kbd> <kbd>R</kbd> in the editor) detects faces and sensitive text such as email addresses, phone numbers, IDs and credentials locally. Pixelate or blur matches in one undoable group. Choose categories and automatic redaction in **Settings → Capture**. Review the result before sharing.
- **Capture History** searches saved captures by file name and screenshot text. Reopen the editable document when available. Choose **Text only** to search OCR results. Click **Copy Text** or press **⌘⇧C** on a focused image to copy its text.
- In **Capture History**, the two rows below the search bar compare **Entire library** with **Current filter**. Each row counts all items, favorites, items with nonblank indexed OCR text, distinct tag names and captures from the last 7 days. This period runs from local midnight six days ago through now. Counts include matches on every page, regardless of selection.
  - Click **Copy Summary** to copy both rows as a Markdown table. It contains only labels and counts, with no file names, paths, tag names or OCR text. Copying leaves history unchanged. The button is disabled when the library is empty or no items match.
  - The window checks the local time every minute and again when you click **Copy Summary**, **Copy OCR List**, **Copy List** or **Copy OCR**. With a date filter active, editing the search also checks the time immediately. Results and counts update together. Only selections still in range stay checked. If **Today** becomes empty, **Copy Summary** is disabled and **Copy OCR List** explains that nothing matches. The clipboard stays unchanged.
  - Changing languages updates the copy buttons and their help in the open window. **Copy Summary**, **Copy OCR List** and **Copy List** use the language selected when you clicked. The notification uses the current language. A newer history copy request, closing the window or a clipboard change cancels a pending write.
- In **Capture History**, use **Quick filter** below the overview to switch between **All**, **Favorites**, **With OCR text** and **Without OCR text**. Each count covers every page after applying the search, capture time, type, tag status, OCR length, tag and existing checkboxes. Switching segments leaves those conditions in place. A favorite can also count toward either OCR group.
  - **With OCR text** includes captures with nonblank indexed text even when the search matches only the file name. **Text only** requires the keywords to appear in the text itself. **Without OCR text** includes missing and blank text. Neither OCR group includes recordings or starts recognition.
  - Switching segments returns to page one and keeps matching checks. **Current filter**, **Copy Summary** and **Copy OCR List** follow the selected segment. **All** clears just the quick filter. Use **Clear Filters** to reset everything, or **Show all captures** when nothing matches.
- In **Capture History**, use **Tag status** to switch between **All**, **Tagged** (one or more tags) and **Untagged** (no tags). Each capture counts once, even with multiple tags.
  - Choose **Favorites** and set **Tag status** to **Untagged** to find favorites that need a tag. If a specific tag is selected, choose **All Tags** to see these results. To see **Tagged** captures, leave the **Untagged** checkbox unchecked.
  - Switching tag status returns to page one and keeps matching checks. The overview, **Copy Summary** and **Copy OCR List** follow the results across all pages. Choose **All** in this row to clear only tag status. **Clear Filters** resets everything. When the library has captures but none match, choose **Show all captures**.
- In **Capture History**, use **OCR length** to choose **All**, **No text**, **Short text** (1–100 characters) or **Long text** (more than 100). Lumora trims leading and trailing whitespace, then counts Unicode scalar values, including internal spaces and line breaks. This filter reads the index without running OCR.
  - **No text** in this row includes recordings and captures with missing or blank OCR text. Changing length leaves the search scope unchanged. A recording that matches existing indexed text still counts as **No text** in this row and contributes no OCR text to the overview or Markdown list. The **No text** checkbox and **Without OCR text** under **Quick filter** still exclude recordings.
  - Each of the three rows counts all pages using the other two rows, search terms, capture time, type, a specific tag and the checkboxes. For example, combine **Favorites**, **Tagged** and **Long text** to find tagged favorites with over 100 characters of OCR text.
  - Changing length returns to page one and keeps checked matches. The overview, **Copy Summary** and **Copy OCR List** use the full filtered results. **All** clears only the length condition. Use **Clear Filters** to reset everything or **Show all captures** when nothing matches.
- In **Capture History**, **Capture time** defaults to **All time**. Choose **Today** for captures since local midnight, **This week** for captures since Monday or **This month** for captures since the 1st. **Last 7 days** and **Last 30 days** include today and the previous 6 or 29 calendar days. Each range includes the first instant of its first day through now, using the Mac’s local calendar even across daylight saving changes, month boundaries and leap days.
  - The count includes every page after search, tags, type, quick filter, tag status, OCR length, favorites and text filters are applied. For example, combine **This week**, **Untagged** and **No text** to find this week’s captures that still need tags and OCR text. Changing the range returns to page one and keeps checks on matching items. **All time** removes only the date restriction. Hidden items stay unchecked.
  - Choose **Clear Filters** beside the overview to clear the search and all filters in one click. If nothing matches, choose **Show all captures** in the empty view. An empty library shows **No captures yet**. Reopening Capture History or restarting Lumora restores **All time**.
- In **Capture History**, choose **Saved Filters** → **Save Current Filters…** to name the current combination of type, capture time, quick filter, tag status, OCR length, favorites, tags, text filters and search terms. Names must be nonempty and unique after trimming spaces and ignoring case.
  - Choose a name in **Saved Filters** to restore all conditions, including **Untagged** and **No text**. Older presets default to **All** for any missing **OCR length**, **Tag status** or **Quick filter** setting. Relative dates are recalculated at that moment. The count includes matches on every page. Changing only the time range, quick filter, tag status, OCR length, **Untagged** or **No text** keeps matching selections. Changes to the type, **Favorites only**, a specific tag, **Text only** or search terms clear the selection.
  - Use **Rename Saved Filter…** or **Delete Saved Filter…** in the same menu. Deleting a filter leaves captures intact. Names and search text are saved locally in `settings.toml` and survive restarts. Reopen the menu to apply a saved filter after restarting.
- **History cleanup**. In **Settings → General → Keep history**, choose **Keep everything** (default), **30 days**, **90 days** or **180 days**. **Keep favorites during cleanup** and **Keep tagged captures during cleanup** are independent and on by default. Either protection is enough to keep a capture. These settings survive restarts.
- In **Capture History**, choose **Preview Cleanup…** when older captures qualify. The preview covers the entire history, even when filtered. It shows the number of captures and their total file size, including linked documents and recording sidecars. Only **Move to Trash** confirms the move and updates the index. Cancel leaves files in place. Cleanup never runs automatically. You can still move a protected capture to the Trash manually.
- **Find Duplicates…** in **Capture History** checks all screenshots, including those hidden by filters. Lumora matches the same file or identical PNG bytes locally. It also flags possible matches with equal pixel dimensions, file sizes within 5% and at least 90% OCR text similarity. Short or repetitive text alone does not qualify.
  - Compare thumbnails, names and dates. The first choice is a protected screenshot if available, then the newest. Choose **Keep** and **Use Choice**, or **Skip Group**. Favorites and tagged screenshots always stay, regardless of retention settings. **Cancel** discards the whole review.
  - Check the paths and counts before choosing **Move to Trash**. Paired editable documents move too and can differ even when the PNGs match. Changed files are skipped. Each failure is listed separately, and remaining items are still processed. Restore moved files from the Trash.
- **Favorites** in Capture History. Click the star next to a file name to **Add to Favorites** or **Remove from Favorites**. Choose **Favorites only** to narrow the current type, file name or OCR search. It also works with **Text only**. Stars survive restarts and edits.
- Select several history rows to **Favorite Selected** or **Unfavorite Selected** in one step.
- In **Capture History**, check items and choose **Copy List** in the selection bar. **Select All** includes every filtered match across pages. Lumora copies a Markdown list to the clipboard with **Favorites** first, then **Not in Favorites**, each in display order. Empty groups are omitted. The notification shows the total and both group counts.
  - To list favorites alone, turn on **Favorites only** before selecting items. Changing that filter clears the selection.
  - The list includes only file names for selected screenshots, recordings and standalone documents. It omits folders, tags, OCR text and window details. Different files with the same name appear separately. Copying leaves stars, tags and files unchanged. With nothing selected, **Copy List** is disabled and the clipboard stays unchanged.
- Click **Copy OCR List** next to **Copy Summary** in **Capture History** to copy every filtered result across all pages as Markdown. No selection is needed. The list follows display order and leaves your checks unchanged.
  - Each heading shows the local date (YYYY-MM-DD) and file name. Indexed OCR appears in a literal text block. Entries without usable text, including recordings and replaced files, are marked *No OCR text.* The list omits folder paths and window details.
  - Lumora confirms a successful copy. If nothing matches or none of the matches has text, it explains why and leaves the clipboard unchanged.
- In **Capture History**, check screenshots and click **Copy OCR** in the selection bar. **Select All** includes every filtered match across pages. Lumora copies one Markdown document to the clipboard in display order, with a file name heading and a text block for each screenshot. It leaves out paths, timestamps and window details.
  - This uses indexed OCR only (up to 20,000 characters per screenshot). It does not run OCR again. Missing or blank text, replaced files, recordings and standalone documents are skipped. The notification shows how many screenshots had text and how many items were skipped.
  - **Copy OCR** is disabled with nothing selected. If everything is skipped, Lumora shows a warning and leaves the clipboard unchanged.
- **Export OCR Markdown…** in Capture History saves one file in history order. Check individual captures or use **Select All** for every filtered match across pages. With nothing selected, the button is disabled and a hint appears.
  - The export button stays disabled until you cancel the save dialog or the write finishes. Repeated clicks cannot start a second save.
  - Each entry shows the file name, UTC capture time and indexed OCR text in a code block. The history cards and capture-time range use the Mac’s local time zone. For window captures, Lumora keeps the source app and window title in local history when available. If a file is replaced, Lumora omits the previous capture’s source and OCR text. The entry counts as skipped until the new capture has text. Review titles before sharing.
  - Missing or blank text is marked as skipped. The Markdown file and save confirmation show how many entries had text and how many were skipped, even if all were skipped.
- In **Capture History**, check **No text** next to **Text only** to find screenshots and standalone documents with missing, empty or whitespace-only indexed OCR text. Both text checkboxes exclude recordings. If **Recordings** is selected, change the type or turn off the text filter. Choose **Screenshots** to exclude standalone documents.
  - Checking either box clears the other. Neither changes **OCR length**. With **No text** checked, search matches only file names, including the name of a linked document. **Matches without text** counts matching items across all pages, including unloaded pages, after applying the other filters and search terms. With **Untagged** also checked, **Untagged matches without text** counts items that meet both conditions.
  - Toggling **No text** returns to page one and keeps checked matches across pages. When OCR adds text, the item leaves the results and loses its checkmark. Hidden items stay unchecked when they return. With no matches, **Show all captures** clears every filter.
  - The filter reads the index without starting OCR. A blank result can also mean recognition failed. When the index detects a replaced file, the old text stops counting. The replacement matches until it has usable text. Older saved filters leave the **No text** checkbox unchecked. If a hand-edited filter enables both checkboxes, **Text only** wins.
- In **Capture History**, check **Untagged** next to **All Tags** to find captures with no tags. **Untagged matches** counts items across all pages after applying the type, time range, **Favorites only**, search terms and any text filter. Choose **Screenshots** to exclude recordings and standalone documents.
  - The **Untagged** checkbox clears a specific tag, and choosing a tag unchecks the box. Neither changes **Tag status**. A tag named “Untagged” is still a regular tag. Uncheck the box to keep the other filters. With no matches, **Show all captures** resets all filters.
  - Toggling **Untagged** returns to the first page. Checked matches stay checked across pages. Adding a first tag removes the capture from this view and clears its checkmark. Hidden selections do not return automatically.
- **Tags** in Capture History. Select one or more captures, type a tag name or pick an existing one, then choose **Add Tag** or **Remove Tag**. Each action changes just that tag on the selection. Names are case-sensitive and can include spaces. Choose a tag in **All Tags** to combine it with the type, **Favorites only**, file name or OCR search, including **Text only**. Choose **All Tags** again to clear just the tag filter.
  - **Select All** includes matches on later pages. With nothing checked, **Add Tag** and **Remove Tag** are disabled. Adding a tag twice or removing an absent tag leaves that capture unchanged.
  - To change a tag throughout Capture History, open the **All Tags** menu and choose **Rename or Merge Tag…**. Choose the source tag, type a new name or pick an existing tag, then click **Save**. For an existing name, confirm **Merge**. Each capture keeps one copy of the destination tag and all unrelated tags.
  - To remove a tag from the whole library, choose **All Tags** → **Delete Tag Everywhere…**. Pick an existing tag, click **Choose**, check the name and confirm **Delete Tag**. This cannot be undone. Captures, other tags, favorites and OCR text stay intact. If you were filtering by that tag, Lumora clears only the tag filter.
  - Rename, merge and delete work without a selection and include later pages and captures hidden by filters. Lumora saves the whole change in one atomic index update. If saving fails, the original tags and filter remain. After a rename or merge, the active tag filter follows the new name. Checked matches stay checked, and the list and both overview rows refresh. Saved filters keep their original names and search conditions.
- **[Keyboard and VoiceOver](docs/history-keyboard.md#english)** in Capture History. Press **⌘F** to search and **⌘⇧F** to focus the first result. Use the arrow keys to browse, Space to select and Return to open.
- **[Batch export](docs/export-queue.md#english)**. Select screenshots or recordings in Capture History, or use **Select All** for every filtered match across pages. Choose **Export…** and a folder. Each batch saves the copies and a `Lumora Export.json` manifest with the final file names, capture times, tags and indexed OCR text. Name conflicts get numbered suffixes. Failed items do not stop the batch. Review each error or retry failed files in **Export Queue…**. Cancelling keeps completed copies and discards the unfinished manifest.

### From recording to tutorial

- **Pause Recording** in the menu bar finishes the current segment and stops capture. Choose **Resume Recording…**, select the `.lumorarec` folder and choose a target with the same pixel dimensions. Keep the original codec, system audio and microphone settings. Stop to combine the segments into a new MP4 without the pause.
- **Save Interrupted Recording…** opens the same folder picker after a pause or a crash. It saves the playable segments without restarting capture. A crash can lose the unfinished tail, including the entire first segment if no fragment was complete. Click logs are written at segment boundaries. Drafts live beside the output, or in the temporary folder when saving to disk is off. Temporary drafts are subject to seven-day cleanup. Native recovery still needs testing on macOS.
- **Clicks and keystrokes.** The optional HUD is off by default. It shows shortcuts and special keys using the current keyboard layout. It skips plain typing and suppresses output during secure input. Lumora records click times, positions and apps in `<movie>.events.json`. It does not log keystrokes.
- **Make Tutorial** turns a recording and its click log into a guide with highlighted frames and editable steps. Export Markdown or a self-contained HTML page.
- **Trim / GIF** uses the range selected from a recording card or history. A saved video gets a trimmed copy. Temporary recordings are trimmed in place. Click times and subtitles shift with the edit. Tutorial steps do not carry over.
- **Transcription** uses on-device Apple Speech by default. Select the language and audio source in **Settings → Recording**. Review the summary and chapters, then choose caption size, top or bottom placement and an optional background box. Edits persist in `<movie>.transcript.json`.

### Local-first processing

Capture, annotation, OCR and rule-based redaction run on your Mac. **AI Writing** is off by default. Connect a provider such as OpenAI, DeepSeek or local Ollama, then use <kbd>⌘</kbd> <kbd>J</kbd> for captions, alt text, translation or summaries. The editor sends recognised and annotation text by default and skips cropped or redacted regions. Sending the screenshot requires opting in. The optional AI redaction check sends recognised text.

Apple Speech can use Apple’s servers if you allow it. Choosing a Whisper-compatible cloud endpoint sends audio to that provider (up to 25 MB). To share a redacted screenshot, review and send the exported PNG. The editable document retains the original image.

## Language support

Fresh installs of the current app start in **English**. In **Settings → General → Language**, choose **English**, **简体中文**, **繁體中文** or **System Default**. Existing choices are preserved. System Default follows the first supported macOS language, including `zh-Hans` / `zh-CN` and `zh-Hant` / `zh-TW` / `zh-HK` / `zh-MO`. The v0.7.0 prerelease starts with System Default.

## Keyboard shortcuts

Option-Shift avoids clashing with macOS's own <kbd>⇧</kbd><kbd>⌘</kbd><kbd>3</kbd>/<kbd>4</kbd>/<kbd>5</kbd>. Rebind everything in **Settings → Shortcuts**.

| Global | Shortcut |
|---|---|
| Capture area | <kbd>⌥</kbd> <kbd>⇧</kbd> <kbd>4</kbd> |
| Capture fullscreen | <kbd>⌥</kbd> <kbd>⇧</kbd> <kbd>3</kbd> |
| Capture window | <kbd>⌥</kbd> <kbd>⇧</kbd> <kbd>5</kbd> |
| Capture Text (OCR) | <kbd>⌥</kbd> <kbd>⇧</kbd> <kbd>2</kbd> |
| Record screen (start / stop) | <kbd>⌥</kbd> <kbd>⇧</kbd> <kbd>R</kbd> |
| Open captures folder | <kbd>⌥</kbd> <kbd>⇧</kbd> <kbd>O</kbd> |
| Capture history | <kbd>⌥</kbd> <kbd>⇧</kbd> <kbd>H</kbd> |
| Scrolling capture (start / done) | <kbd>⌥</kbd> <kbd>⇧</kbd> <kbd>S</kbd> |

| In the capture overlay | Key |
|---|---|
| Move the selection while dragging | <kbd>Space</kbd> |
| Lock the aspect ratio | <kbd>⇧</kbd> |
| Nudge 1 pt · 10 pt · resize | <kbd>←</kbd> <kbd>↑</kbd> <kbd>→</kbd> <kbd>↓</kbd> · with <kbd>⇧</kbd> · with <kbd>⌥</kbd> |
| Temporarily disable edge snapping | hold <kbd>⌥</kbd> while dragging |
| Copy the colour under the loupe (hex) | <kbd>C</kbd> |
| Confirm (or double-click) | <kbd>Enter</kbd> |
| Cancel | <kbd>Esc</kbd> |

## Install

**For the latest features**, build from the current source. To try the v0.7.0 prerelease, look for `Lumora-0.7.0.dmg` under Releases, drag Lumora to Applications and launch it from Finder. That build is ad-hoc signed. See [Troubleshooting](#troubleshooting) if permissions need refreshing.

**Homebrew is still a draft.** The [cask template](packaging/homebrew/lumora.rb) has a placeholder checksum. Publication needs a signed, notarized DMG and its actual SHA-256.

### Build from source

Use macOS 14 or later with the Xcode command-line tools and stable Rust (workspace minimum 1.80). From the repository root, run one of the following.

```sh
# Run a debug build in the terminal
cargo run -p lumora

# Or build a universal app and DMG for Apple Silicon and Intel
scripts/bundle.sh
```

The local bundle uses ad-hoc signing by default on an untagged checkout. Open `dist/Lumora.app` in Finder to grant permissions to the app itself. The [signing guide](docs/signing.md) covers local Developer ID signing and notarization.

### Release checks

- The [CI workflow](.github/workflows/ci.yml) runs tests on Linux and macOS, checks formatting and Clippy for the Mac build, and packages a universal app. Actions are pinned to commit SHAs with read-only repository permissions. Workflow and shell lint, dependency audits and `lumora-core` coverage are documented in [English](docs/ci.md), [简体中文](docs/ci.zh-CN.md) and [繁體中文](docs/ci.zh-TW.md).
- Branch and pull request builds can fall back to ad-hoc signing. For `v*` tags, [release preflight](scripts/release-preflight.sh) requires complete Developer ID signing credentials and one complete notarization method before packaging. Missing credentials or failed notarization stop the tag build. The workflow uploads a DMG artifact. Publishing a release is a separate step. See the [signing guide](docs/signing.md).

Quick Access and Capture History can copy a local file link. Choose private or public access for 1 hour or 7 days. Manage Local Links lets you copy again or revoke. Direct file access lasts until cleanup. See [English](docs/sharing.md), [简体中文](docs/sharing.zh-CN.md) and [繁體中文](docs/sharing.zh-TW.md).

### Permissions

On first launch without Screen Recording access, Lumora explains what needs it. Choose **Request Access** to ask macOS or **Not Now** to work with saved files. Reopen the [permission guide](docs/onboarding.md#english) from **Lumora → Screen Recording Permission…** in the menu bar. Login launches stay quiet.

| Permission | Needed for |
|---|---|
| **Screen Recording** | Every screenshot and recording (required) |
| **Microphone** | Recording your voice, only when the microphone is turned on in Settings → Recording |
| **Speech Recognition** | Apple Speech transcription when you request subtitles |
| **Input Monitoring** | The keystroke HUD while recording, only when it is turned on in Settings → Recording (listen-only; nothing is stored) |
| **Keychain** | Storing and reading your AI provider's API key (`app.lumora.ai`), only if you use AI features |

Scrolling capture needs neither Accessibility nor Input Monitoring access.

## Known limitations

- **Hardware testing is ongoing.** Early tests on a Mac mini M4 exposed issues fixed in v0.6.1–v0.6.3. Wheel-driven stitching, keyboard-layout changes during recording, live subtitle preview and the signed release path still need verification on real Macs. See the [hardware checklist](STATUS.md).
- **Displays and scrolling.** Screenshots can span displays. A recording spanning displays is clipped to one. Scrolling capture stops at 20,000 pixels in height or after 12 consecutive frames fail to align once scrolling has begun. Lumora keeps the stitched portion.
- **Transcription.** On-device speech recognition depends on language availability. Audio-only recordings have no video frame to preview.
- **Ad-hoc builds.** After an update macOS may ask again for capture, microphone or other permissions and Keychain access.

### Troubleshooting

**Where is the window?** Lumora lives in the menu bar. Open it again from Finder or Spotlight to show Settings. On macOS 26, check **System Settings → Menu Bar** if the icon is hidden.

**Capture does nothing.** Launch the copy in `/Applications` from Finder. Running the binary from a terminal can assign Screen Recording permission to the terminal. In **System Settings → Privacy & Security → Screen & System Audio Recording**, remove a stale entry if necessary, then grant access and relaunch. To reset just Lumora’s capture permission, run `tccutil reset ScreenCapture com.lumora.app`.

**Scrolling capture stops early.** Keep the pointer over the scrolling area and scroll more slowly. In `~/Library/Logs/Lumora/lumora.log`, look for `scrolling capture summary` and `scrolling capture frames`. Set `LUMORA_DEBUG=1` for detailed logging. Remove private information before sharing log excerpts.

<details>
<summary><b>Developing on Linux or in CI</b></summary>

<br>

Run the same platform-independent tests as the Linux CI job.

```sh
cargo test --locked -p lumora-core -p lumora-ui -p lumora-capture -p lumora-ai
```

Use a freshly built `lumora-core` library to test Capture History offline with a simulated clock, window and clipboard. The test runs without AppKit or real captures.

The same suite tests week and month rollovers, cross-page counts, selections and OCR copies with **OCR length**, **Tag status**, **No text** and **Untagged**, saved filters, tag edits outside filters, merge and deletion confirmation, rollback on write failure, filter clearing, localized messages and the list and overview after late callbacks or reopening the window. It writes only a synthetic index under `target/`.

```sh
bash scripts/test_history_overview.sh target/debug/liblumora_core.rlib target/debug/deps
```

With the Apple targets installed, you can also type-check the app from another host.

```sh
rustup target add aarch64-apple-darwin x86_64-apple-darwin
cargo check --workspace --target aarch64-apple-darwin
cargo clippy --workspace --all-targets --target x86_64-apple-darwin -- -D warnings
```

</details>

<details>
<summary><b>Settings & logs</b></summary>

<br>

Settings are stored as TOML at `~/Library/Application Support/Lumora/settings.toml`. Missing keys fall back to defaults, unknown keys are ignored, and a corrupt file is moved aside to `settings.toml.bak`. A cleared shortcut is saved as `""` and stays cleared.

The capture history index (`history.json`) stores file names, dimensions, OCR text, favorites and tags. It sits beside the settings file, along with a `Thumbnails/` cache. Tags survive edits, rescans and restarts. A scan can rebuild the file list and thumbnails, but deleting the index removes your stars and tags. For log locations and debugging, see [Troubleshooting](#troubleshooting).

</details>

## Architecture

<p align="center">
  <img src="assets/readme/architecture.svg" width="720" alt="Five crates, dependencies pointing down: apps/lumora on top, then lumora-ui, lumora-ai and lumora-capture, all resting on lumora-core">
</p>

Lumora uses Rust and typed `objc2` bindings to AppKit, Core Animation and ScreenCaptureKit. The workspace keeps selection, spring motion and document logic independent of macOS.

| Crate | What it owns |
|---|---|
| [`apps/lumora`](apps/lumora) | The binary: `NSApplication`, status item, hidden main menu, Carbon hotkeys, app state and the capture / record / OCR / redaction / tutorial / transcription flows |
| [`lumora-ui`](crates/lumora-ui) | AppKit + Core Animation: overlay, Quick Access, pins, shutter, countdown, recording HUD, settings, onboarding, annotation editor + beautify panel + AI sheet, Capture Text actions panel, click-ripple overlay, tutorial, transcript and capture-history windows |
| [`lumora-ai`](crates/lumora-ai) | OpenAI-compatible streaming chat and `/audio/transcriptions` clients, Keychain key storage |
| [`lumora-capture`](crates/lumora-capture) | ScreenCaptureKit, ImageIO, AVFoundation (incl. `AVCaptureSession` mic on macOS 14), pasteboard, beautify renderer, Vision OCR + face detection, tutorial frame rendering, Apple Speech transcription |
| [`lumora-core`](crates/lumora-core) | Pure Rust: geometry, springs, selection state machine, snapping, settings, file names, hotkey parsing, layout, recording state machine, beautify model, `.lumora` document format, AI settings / prompts / stream parsing, redaction detectors, table / code extraction, click log, tutorial model + export, transcript (SRT / VTT, chapters, summary, burn-in layout), temp-folder cleanup, capture-history index, share adapter contracts and local-file lifecycle |

Deep dives: [ARCHITECTURE.md](ARCHITECTURE.md) (threading, data flow, coordinate spaces) · [DESIGN.md](DESIGN.md) (colour, shape, type and motion tokens).

## Roadmap

| Stage | Status |
|---|---|
| v0.7.0 prerelease | Wheel-driven scrolling capture, layout-aware keystroke labels and a live preview for burned-in subtitles. |
| Current source | English by default, Simplified and Traditional Chinese, annotation styles, schema 2, stricter CI and tag checks. |
| Next | Test on Apple Silicon and Intel, including macOS 14 and 15. Verify a Developer ID signed and notarized build on hardware. |
| Later | Homebrew distribution, Sparkle updates, webcam overlay and Shortcuts integration. |

- [x] **v0.1 — capture & record:** area / window / fullscreen capture on frozen frames, Quick Access, pins, screen recording, settings, onboarding
- [x] **v0.2 — annotate:** annotation editor, OCR (Capture Text), toast HUD, zh-Hans localisation, app icon, window-only mode, multi-display areas
- [x] **v0.3 — beautify:** backgrounds, padding, shadow, window frame, aspect ratios; editable `.lumora` documents
- [x] **v0.4 — AI Writing:** captions, step guides, alt text, polish, translate, summarize with your own provider
- [x] **v0.5 — AI combo:** Smart Redaction (on-device detection, one-click pixelate / blur, optional AI check); OCR actions panel and screenshot → table / code, local-first; click ripples, click-event log and microphone on macOS 14; recording → step-by-step tutorial; subtitles, summary and chapters (on-device or cloud, SRT / VTT)
- [x] **v0.5.1 — polish:** PNG clipboard, one OCR pass per capture (AI Writing skips cropped / redacted text), no Keychain prompts on the main thread, sturdier transcript window, clearer subtitle errors, scrollable Settings tabs

- [x] **v0.6 — history & recording extras:** capture history window (<kbd>⌥</kbd><kbd>⇧</kbd><kbd>H</kbd>), keystroke HUD, trim + GIF export, burn-in subtitles, scrolling capture (<kbd>⌥</kbd><kbd>⇧</kbd><kbd>S</kbd>)

- [x] **v0.7.0 — scrolling, keystrokes, subtitles:** scroll-wheel driven scrolling capture, keyboard-layout-aware keystroke labels, live preview for burned-in subtitles (awaiting hardware QA)

**v0.7 — next**

- [ ] Real-Mac bring-up on Apple Silicon + Intel (macOS 14 & 15) and bug fixes
- [ ] Developer ID signing + notarization in CI — pipeline ready ([docs/signing.md](docs/signing.md)), needs an Apple Developer account

**Later**

- [ ] Sparkle updates, Homebrew cask
- [ ] Editor polish, native recording recovery tests and webcam bubble, cloud share links, Shortcuts automation
- [ ] Mac App Store variant, more localisations (ja, de, fr, es)

Full details in [ROADMAP.md](ROADMAP.md) and [CHANGELOG.md](CHANGELOG.md).
See the [test status](STATUS.md) for current hardware verification notes.

## Contributing

If you try Lumora on a Mac, open an issue with your chip, macOS version, build or tag, and steps to reproduce any problems.

- Discuss larger changes in an issue first.
- Run `cargo fmt --all -- --check`, `cargo clippy --locked --workspace --all-targets -- -D warnings` and `cargo test --locked --workspace` on a Mac.
- Keep `crates/lumora-ui/src/tokens.rs` and [DESIGN.md](DESIGN.md) in sync.
- Confine unsafe code to FFI calls and document each block with a `SAFETY:` comment.

### Rebuild the README images

Run `python3 scripts/render_readme.py` with Pillow, NumPy, Noto Sans Display and Noto Sans CJK. The [renderer](scripts/render_readme.py) lists the tested versions and accepts `--fonts DIR`. It regenerates the covers, editor and subtitle illustrations, and the [bilingual preview](assets/readme/cover-preview.jpg) offline. The four animated SVGs are separate assets.

## License

[MIT](LICENSE) © lyinet
