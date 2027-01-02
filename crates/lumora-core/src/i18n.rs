//! Localisation: every user-facing string, keyed by [`Msg`], in English,
//! Simplified Chinese and Traditional Chinese.
//!
//! The table is a single macro invocation so adding a key without a
//! translation is a compile error, and the tests below check what the
//! compiler can't (empty strings, mismatched `{0}` placeholders, ellipsis
//! and shortcut glyph consistency across all three languages).
//!
//! The active language is process-global ([`set_language`]); the app sets
//! it at launch from settings (`general.language`) and the system's
//! preferred languages, and again whenever the setting changes.

use std::fmt::Display;
use std::sync::atomic::{AtomicU8, Ordering};

use serde::{Deserialize, Serialize};

/// A UI language Lumora ships.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Language {
    #[default]
    En,
    ZhHans,
    ZhHant,
}

impl Language {
    pub const ALL: [Language; 3] = [Language::En, Language::ZhHans, Language::ZhHant];

    /// BCP 47 tag.
    pub fn tag(self) -> &'static str {
        match self {
            Language::En => "en",
            Language::ZhHans => "zh-Hans",
            Language::ZhHant => "zh-Hant",
        }
    }

    /// Match one BCP 47 tag (`"zh-Hans-CN"`, `"en_GB"`, `"zh-TW"` …).
    pub fn from_tag(tag: &str) -> Option<Language> {
        let mut parts = tag.split(['-', '_']).map(str::to_ascii_lowercase);
        let primary = parts.next()?;
        match primary.as_str() {
            "en" => Some(Language::En),
            "zh" => {
                let rest: Vec<String> = parts.collect();
                if rest.iter().any(|part| part == "hant" || part == "tw" || part == "hk" || part == "mo") {
                    Some(Language::ZhHant)
                } else {
                    Some(Language::ZhHans)
                }
            }
            _ => None,
        }
    }

    /// The first supported language in the user's preference order
    /// (`NSLocale.preferredLanguages`), else English.
    pub fn from_preferred<S: AsRef<str>>(preferred: &[S]) -> Language {
        preferred.iter().find_map(|t| Language::from_tag(t.as_ref())).unwrap_or_default()
    }
}

/// The language setting: follow the system, or force one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum LanguagePref {
    #[serde(rename = "system")]
    System,
    #[default]
    #[serde(rename = "en")]
    English,
    #[serde(rename = "zh-Hans")]
    SimplifiedChinese,
    #[serde(rename = "zh-Hant")]
    TraditionalChinese,
}

impl LanguagePref {
    pub const ALL: [LanguagePref; 4] = [
        LanguagePref::System,
        LanguagePref::English,
        LanguagePref::SimplifiedChinese,
        LanguagePref::TraditionalChinese,
    ];

    /// Resolve against the system's preferred languages.
    pub fn resolve<S: AsRef<str>>(self, preferred: &[S]) -> Language {
        match self {
            LanguagePref::System => Language::from_preferred(preferred),
            LanguagePref::English => Language::En,
            LanguagePref::SimplifiedChinese => Language::ZhHans,
            LanguagePref::TraditionalChinese => Language::ZhHant,
        }
    }

    /// Label in the Settings popup. Language names are shown in their own
    /// language so a user stuck in the wrong one can find theirs.
    pub fn label(self) -> &'static str {
        match self {
            LanguagePref::System => tr(Msg::LanguageSystem),
            LanguagePref::English => "English",
            LanguagePref::SimplifiedChinese => "简体中文",
            LanguagePref::TraditionalChinese => "繁體中文",
        }
    }
}

static CURRENT: AtomicU8 = AtomicU8::new(0);

/// Set the process-wide UI language.
pub fn set_language(lang: Language) {
    CURRENT.store(lang as u8, Ordering::Relaxed);
}

/// The process-wide UI language.
pub fn language() -> Language {
    match CURRENT.load(Ordering::Relaxed) {
        1 => Language::ZhHans,
        2 => Language::ZhHant,
        _ => Language::En,
    }
}

/// The string for `msg` in the current language.
pub fn tr(msg: Msg) -> &'static str {
    msg.text(language())
}

/// [`tr`] with `{0}`, `{1}`, … replaced by `args`.
pub fn trf(msg: Msg, args: &[&dyn Display]) -> String {
    format_args_into(tr(msg), args)
}

/// Replace `{n}` placeholders in `template`.
pub fn format_args_into(template: &str, args: &[&dyn Display]) -> String {
    let mut out = template.to_string();
    for (i, a) in args.iter().enumerate() {
        out = out.replace(&format!("{{{i}}}"), &a.to_string());
    }
    out
}

macro_rules! messages {
    ($($key:ident => $en:expr, $zh_hans:expr, $zh_hant:expr;)*) => {
        /// A user-facing string.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum Msg { $($key),* }

        impl Msg {
            /// Every key, for exhaustive tests.
            pub const ALL: &'static [Msg] = &[$(Msg::$key),*];

            /// The string in `lang`.
            pub const fn text(self, lang: Language) -> &'static str {
                match lang {
                    Language::En => match self { $(Msg::$key => $en),* },
                    Language::ZhHans => match self { $(Msg::$key => $zh_hans),* },
                    Language::ZhHant => match self { $(Msg::$key => $zh_hant),* },
                }
            }
        }
    };
}

messages! {
    // -- app & menu ---------------------------------------------------------------
    AppName => "Lumora", "Lumora", "Lumora";
    CaptureArea => "Capture Area", "截取区域", "擷取區域";
    CaptureFullscreen => "Capture Fullscreen", "截取全屏", "擷取全螢幕";
    CaptureWindow => "Capture Window", "截取窗口", "擷取視窗";
    CaptureText => "Capture Text", "识别文字", "辨識文字";
    RecordScreen => "Record Screen", "录制屏幕", "錄製螢幕";
    PauseRecording => "Pause Recording", "暂停录制", "暫停錄製";
    ResumeRecording => "Resume Recording…", "继续录制…", "繼續錄製…";
    RecoverRecording => "Save Interrupted Recording…", "保存中断的录屏…", "儲存中斷的錄影…";
    ChooseRecordingDraft => "Choose a .lumorarec recording folder", "选择 .lumorarec 录屏文件夹", "選擇 .lumorarec 錄影資料夾";
    RecordingResumeTarget => "Choose what to record next", "选择续录目标", "選擇續錄目標";
    RecordingRecovered => "Recording recovered", "录屏已恢复", "錄影已復原";
    RecordingStillFinishing => "This recording is still being saved. Try again later or reopen Lumora.", "录屏仍在保存，请稍后重试或重新打开 Lumora。", "錄影仍在儲存，請稍後重試或重新開啟 Lumora。";
    RecordingPaused => "Recording paused", "录制已暂停", "錄製已暫停";
    RecordingPausedDetail => "Choose Resume Recording or Save Interrupted Recording and select {0}.", "从菜单选择“继续录制”或“保存中断的录屏”，然后选择 {0}。", "從選單選擇「繼續錄製」或「儲存中斷的錄影」，再選擇 {0}。";
    RecordingDraftInvalid => "No playable recording found. Check the .lumorarec folder.", "没有可播放的录屏，请检查 .lumorarec 文件夹。", "沒有可播放的錄影，請檢查 .lumorarec 資料夾。";
    RecordingDraftKept => "Recording interrupted. Recover the draft from the menu.", "录制中断，可从菜单恢复录屏草稿。", "錄製中斷，可從選單復原錄影草稿。";
    RecordingTailSkipped => "The last segment was unreadable. Earlier segments are available.", "最后一段无法读取，可使用之前的片段。", "最後一段無法讀取，可使用先前的片段。";
    RecordingSizeMismatch => "Select the original recording size of {0} × {1} pixels.", "请选择原录屏尺寸 {0} × {1} 像素。", "請選擇原錄影尺寸 {0} × {1} 像素。";
    RecordingProfileMismatch => "Restore the original codec, system audio and microphone settings to resume.", "请恢复原编码器、系统音频和麦克风设置后续录。", "請還原原始編碼器、系統音訊和麥克風設定後續錄。";
    RecordingProcessing => "Preparing recording…", "正在处理录屏…", "正在處理錄影…";
    StopRecording => "Stop Recording", "停止录制", "停止錄製";
    OpenCapturesFolder => "Open Captures Folder", "打开截图文件夹", "開啟截圖資料夾";
    CaptureHistoryMenu => "Capture History…", "截图历史…", "截圖歷史…";
    OpenDocumentMenu => "Open…", "打开…", "開啟…";
    SettingsMenu => "Settings…", "设置…", "設定…";
    PermissionMenu => "Screen Recording Permission…", "屏幕录制权限…", "螢幕錄製權限…";
    QuitLumora => "Quit Lumora", "退出 Lumora", "結束 Lumora";

    // -- overlay ------------------------------------------------------------------
    HintCapture => "Drag to select  ·  Click a window  ·  Space move  ·  ⇧ lock ratio  ·  C copy colour  ·  Esc", "拖动选择  ·  点击窗口  ·  空格移动  ·  ⇧ 锁定比例  ·  C 复制颜色  ·  Esc", "拖動選擇  ·  點擊視窗  ·  空格移動  ·  ⇧ 鎖定比例  ·  C 複製顏色  ·  Esc";
    HintWindow => "Click a window to capture it  ·  Esc to cancel", "点击要截取的窗口  ·  Esc 取消", "點擊要擷取的視窗  ·  Esc 取消";
    HintText => "Drag over the text to copy  ·  Esc to cancel", "拖动框选要复制的文字  ·  Esc 取消", "拖動框選要複製的文字  ·  Esc 取消";
    HintRecord => "Drag for an area  ·  Click a window to record it  ·  Click the desktop for full screen  ·  Esc to cancel", "拖动选区  ·  点窗口录制该窗口  ·  点桌面录制全屏  ·  Esc 取消", "拖動選區  ·  點視窗錄製該視窗  ·  點桌面錄製全螢幕  ·  Esc 取消";
    CopiedHex => "Copied {0}", "已复制 {0}", "已複製 {0}";

    // -- quick access -------------------------------------------------------------
    Copy => "Copy", "拷贝", "複製";
    Save => "Save", "保存", "儲存";
    Annotate => "Annotate", "标注", "標注";
    PinToScreen => "Pin to Screen", "钉在屏幕上", "釘在螢幕上";
    Delete => "Delete", "删除", "刪除";

    // -- recording ----------------------------------------------------------------
    Stop => "Stop", "停止", "停止";
    StopRecordingTip => "Stop Recording ({0})", "停止录制（{0}）", "停止錄製（{0}）";

    // -- onboarding ---------------------------------------------------------------
    WelcomeTitle => "Welcome to Lumora", "欢迎使用 Lumora", "歡迎使用 Lumora";
    OnboardingMenu => "Lumora runs in the menu bar. Choose “{0}” to return here.", "Lumora 在菜单栏中运行。选择“{0}”可回到这里。", "Lumora 在選單列中執行。選擇「{0}」可回到這裡。";
    OnboardingRequired => "Screen Recording · Required for capture", "屏幕录制 · 截图与录屏必需", "螢幕錄製 · 截圖與錄影必需";
    OnboardingAsk => "macOS needs your permission for screenshots, text capture and recording. Choose Request Access to start, or Not Now to keep using saved files.", "截图、提取屏幕文字和录屏都需要 macOS 授权。选择“请求权限”开始，或选“以后再说”继续使用已保存的文件。", "截圖、擷取螢幕文字和錄影都需要 macOS 授權。選擇「要求權限」開始，或選「以後再說」繼續使用已儲存的檔案。";
    OnboardingWaiting => "Waiting for macOS…", "正在等待 macOS…", "正在等待 macOS…";
    OnboardingPrompt => "Respond to the macOS prompt. If no prompt appears, open System Settings and enable Lumora under Privacy & Security → Screen & System Audio Recording.", "请回应 macOS 提示。如果没有提示，打开系统设置，在“隐私与安全性 → 屏幕与系统音频录制”中启用 Lumora。", "請回應 macOS 提示。若沒有提示，請開啟系統設定，在「隱私權與安全性 → 螢幕與系統音訊錄製」中啟用 Lumora。";
    OnboardingMissing => "Screen Recording · Access not detected", "屏幕录制 · 尚未检测到权限", "螢幕錄製 · 尚未偵測到權限";
    OnboardingSettings => "In System Settings → Privacy & Security → Screen & System Audio Recording, turn on Lumora. Return here to check again. If already on, relaunch Lumora.", "前往“系统设置 → 隐私与安全性 → 屏幕与系统音频录制”，启用 Lumora 后返回这里重新检查。若已开启，请重新启动 Lumora。", "前往「系統設定 → 隱私權與安全性 → 螢幕與系統音訊錄製」，啟用 Lumora 後回到這裡重新檢查。若已開啟，請重新啟動 Lumora。";
    OnboardingAllowed => "Screen Recording · Allowed", "屏幕录制 · 已允许", "螢幕錄製 · 已允許";
    OnboardingDone => "Screen Recording is now allowed. If capture still fails, relaunch Lumora.", "已允许屏幕录制。若仍无法截图或录屏，请重新启动 Lumora。", "已允許螢幕錄製。若仍無法截圖或錄影，請重新啟動 Lumora。";
    OnboardingReady => "You can take screenshots, capture text and record your screen. You can change access in System Settings.", "现在可以截图、提取屏幕文字和录屏。你可以在系统设置中更改权限。", "現在可以截圖、擷取螢幕文字和錄影。你可以在系統設定中變更權限。";
    OnboardingShortcut => "Try it from the menu bar with {0}, or press {1}.", "从菜单栏选择“{0}”，或按 {1} 试试。", "從選單列選擇「{0}」，或按 {1} 試試。";
    OnboardingNoShortcut => "To try it, choose {0} from the Lumora menu.", "从 Lumora 菜单中选择“{0}”即可开始。", "從 Lumora 選單中選擇「{0}」即可開始。";
    OnboardingFinder => "If Lumora is missing from the list, open it from Finder and request access again.", "如果列表中没有 Lumora，请从访达打开应用后重新请求权限。", "若清單中沒有 Lumora，請從 Finder 開啟應用程式後再次要求權限。";
    OnboardingOptional => "Optional access by feature", "按功能选用的权限", "依功能選用的權限";
    OnboardingMic => "Microphone · Include your voice in a recording.", "麦克风 · 录屏时录入你的声音。", "麥克風 · 錄影時錄下你的聲音。";
    OnboardingSpeech => "Speech Recognition · Generate subtitles with Apple Speech.", "语音识别 · 使用 Apple 语音识别生成字幕。", "語音辨識 · 使用 Apple 語音辨識產生字幕。";
    OnboardingInput => "Input Monitoring · Show keystrokes while recording.", "输入监控 · 录屏时显示按键。", "輸入監控 · 錄影時顯示按鍵。";
    OnboardingKeychain => "Keychain · Save and read your AI provider credentials.", "钥匙串 · 保存和读取 AI 服务凭据。", "鑰匙圈 · 儲存和讀取 AI 服務憑證。";
    GrantAccess => "Request Access", "请求权限", "要求權限";
    OnboardingCheck => "Check Again", "重新检查", "重新檢查";
    OnboardingFinish => "Done", "完成", "完成";
    OpenSystemSettings => "Open System Settings", "打开系统设置", "開啟系統設定";
    Relaunch => "Relaunch", "重新启动", "重新啟動";
    NotNow => "Not Now", "以后再说", "以後再說";

    // -- launch feedback (v0.6.1) ------------------------------------------------
    ToastRunningTitle => "Lumora is running in the menu bar", "Lumora 正在菜单栏中运行", "Lumora 正在選單列中運行";
    ToastRunningNoShortcuts => "Click the Lumora icon in the menu bar to capture.", "点击菜单栏中的 Lumora 图标即可截图。", "點擊選單列中的 Lumora 圖標即可截圖。";
    ToastMenuBarHiddenTitle => "Lumora is running, but its menu bar icon is hidden", "Lumora 正在运行，但菜单栏图标被隐藏了", "Lumora 正在運行，但選單列圖標被隱藏了";
    ToastMenuBarHiddenDetail => "Allow Lumora in System Settings → Menu Bar, or use the shortcuts.", "请在“系统设置”→“菜单栏”中允许 Lumora，或直接使用快捷键。", "請在“系統設定”→“選單列”中允許 Lumora，或直接使用快速鍵。";

    // -- capture diagnostics (v0.6.1) --------------------------------------------
    ToastBusy => "Lumora is still busy with another capture", "Lumora 仍在进行另一个截图任务", "Lumora 仍在進行另一個截圖任務";
    ToastBusyDetail => "Finish or cancel it first (Esc), then try again.", "请先完成或取消它（Esc），然后再试。", "請先完成或取消它（Esc），然後再試。";
    ToastCaptureStalled => "Screen capture didn’t respond", "屏幕捕获没有响应", "螢幕擷取沒有響應";
    ToastCaptureStalledDetail => "If this keeps happening, reset the Screen Recording permission.", "如果反复出现，请重置“屏幕录制”权限。", "如果反複出現，請重置“螢幕錄製”權限。";
    ToastPermissionMissing => "Screen Recording permission is needed", "需要“屏幕录制”权限", "需要“螢幕錄製”權限";
    ToastPermissionMissingDetail => "Follow the steps in the permissions window.", "请按权限窗口中的说明操作。", "請依照權限視窗中的說明操作。";
    ResetPermissionTitle => "macOS blocked the screen capture", "macOS 阻止了屏幕捕获", "macOS 阻止了螢幕擷取";
    ResetPermissionBody => "Lumora shows as allowed, but macOS still refuses to capture. This happens when the permission belongs to an older build of Lumora (each unsigned update counts as a new app).\n\nTo fix it: in System Settings → Privacy & Security → Screen & System Audio Recording, select Lumora and remove it with “–”, then add it again with “+” (or run tccutil reset ScreenCapture com.lumora.app in Terminal), and relaunch Lumora.", "Lumora 显示为已允许，但 macOS 仍拒绝捕获屏幕。这通常是因为该权限属于旧版本的 Lumora（每次未签名的更新都会被视为新应用）。\n\n解决方法：在“系统设置”→“隐私与安全性”→“屏幕与系统录音”中选中 Lumora，用“–”删除，再用“+”重新添加（或在“终端”中运行 tccutil reset ScreenCapture com.lumora.app），然后重新启动 Lumora。", "Lumora 顯示為已允許，但 macOS 仍拒絕捕獲螢幕。這通常是因為該權限屬於舊版本的 Lumora（每次未簽名的更新都會被視為新應用程式）。\n\n解決方法：在“系統設定”→“隱私權與安全性”→“螢幕與系統錄音”中選中 Lumora，用“–”刪除，再用“+”重新添加（或在“終端”中運行 tccutil reset ScreenCapture com.lumora.app），然後重新啟動 Lumora。";
    ResetPermissionClose => "Close", "关闭", "關閉";

    // -- install location (v0.6.1) ----------------------------------------------
    LocationTitle => "Move Lumora to the Applications folder?", "要将 Lumora 移到“应用程序”文件夹吗？", "要將 Lumora 移到“應用程式”資料夾嗎？";
    LocationTranslocated => "macOS is running Lumora from a temporary, read-only copy, so the Screen Recording permission may not stick and Lumora may not appear in System Settings.\n\nMove it to Applications and Lumora reopens from there.", "macOS 正从一个临时的只读副本运行 Lumora，因此“屏幕录制”权限可能无法保留，Lumora 也可能不会出现在“系统设置”中。\n\n移到“应用程序”后，Lumora 会从那里重新打开。", "macOS 正從一個臨時的僅讀副本運行 Lumora，因此“螢幕錄製”權限可能無法保留，Lumora 也可能不會出現在“系統設定”中。\n\n移到“應用程式”後，Lumora 會從那裡重新開啟。";
    LocationDiskImage => "Lumora is running from the disk image. Permissions granted now won’t carry over to the copy you install, and the disk image goes away when ejected.\n\nMove it to Applications and Lumora reopens from there.", "Lumora 正从磁盘映像中运行。现在授予的权限不会转移到你安装的副本，推出磁盘映像后它也会消失。\n\n移到“应用程序”后，Lumora 会从那里重新打开。", "Lumora 正從磁盤映像中運行。現在授予的權限不會轉移到你安裝的副本，推出磁盤映像後它也會消失。\n\n移到“應用程式”後，Lumora 會從那裡重新開啟。";
    MoveToApplications => "Move to Applications", "移到“应用程序”", "移到“應用程式”";
    LocationMoveFailed => "Couldn’t move Lumora to Applications", "无法将 Lumora 移到“应用程序”", "無法將 Lumora 移到“應用程式”";
    LocationMoveFailedDetail => "{0}\n\nDrag Lumora into the Applications folder in Finder yourself, then open it from there.", "{0}\n\n请在“访达”中手动将 Lumora 拖到“应用程序”文件夹，然后从那里打开。", "{0}\n\n請在“訪達”中手動將 Lumora 拖到“應用程式”資料夾，然後從那裡開啟。";

    // -- settings -----------------------------------------------------------------
    SettingsTitle => "Lumora Settings", "Lumora 设置", "Lumora 設定";
    TabGeneral => "General", "通用", "一般";
    TabShortcuts => "Shortcuts", "快捷键", "快速鍵";
    TabCapture => "Capture", "截图", "截圖";
    TabRecording => "Recording", "录制", "錄製";
    TabAi => "AI Writing", "AI 写作", "AI 寫作";
    SaveCapturesTo => "Save captures to:", "截图保存到：", "截圖儲存到：";
    Choose => "Choose…", "选择…", "選擇…";
    ChoosePrompt => "Choose", "选择", "選擇";
    FileName => "File name:", "文件名：", "檔案名稱：";
    FileNameTokens => "Tokens: {date} {time} {YYYY} {MM} {DD} {hh} {mm} {ss} {kind}", "可用标记：{date} {time} {YYYY} {MM} {DD} {hh} {mm} {ss} {kind}", "可用標記：{date} {time} {YYYY} {MM} {DD} {hh} {mm} {ss} {kind}";
    AfterCapture => "After capture:", "截图后：", "截圖後：";
    CopyToClipboard => "Copy to clipboard", "拷贝到剪贴板", "複製到剪貼板";
    SaveToDisk => "Save to disk", "保存到磁盘", "儲存到磁盤";
    SaveEditableDocument => "Also save an editable .lumora document", "同时保存可编辑的 .lumora 文档", "同時儲存可編輯的 .lumora 文檔";
    ShowQuickAccess => "Show Quick Access card", "显示快速访问卡片", "顯示快速存取卡片";
    OpenEditorAfterCapture => "Open annotation editor", "打开标注编辑器", "開啟標注編輯器";
    HideCardAfter => "Hide card after:", "卡片隐藏时间：", "卡片隱藏時間：";
    Seconds3 => "3 seconds", "3 秒", "3 秒";
    Seconds5 => "5 seconds", "5 秒", "5 秒";
    Seconds6 => "6 seconds", "6 秒", "6 秒";
    Seconds10 => "10 seconds", "10 秒", "10 秒";
    Seconds30 => "30 seconds", "30 秒", "30 秒";
    PlaySounds => "Play sounds", "播放声音", "播放聲音";
    LaunchAtLogin => "Launch at login", "登录时启动", "登錄時啟動";
    LanguageLabel => "Language:", "语言：", "語言：";
    LanguageSystem => "System Default", "跟随系统", "跟隨系統";
    LanguageNote => "Menus and windows update immediately.", "菜单和窗口会立即更新。", "選單和視窗會立即更新。";
    TypeShortcut => "Type shortcut…", "请按快捷键…", "請按快速鍵…";
    ClickToRecord => "Click to record", "点击录制", "點擊錄製";
    AddModifier => "Add ⌃, ⌥ or ⌘", "请加上 ⌃、⌥ 或 ⌘", "請加上 ⌃、⌥ 或 ⌘";
    RestoreDefaults => "Restore Defaults", "恢复默认", "還原預設";
    ShortcutsNote => "Click a field and press keys. ⌫ clears, Esc cancels.", "点击输入框后按下按键。⌫ 清除，Esc 取消。", "點擊輸入框後按下按鍵。⌫ 清除，Esc 取消。";
    ConflictDuplicate => "“{0}” and “{1}” use the same shortcut.", "“{0}”和“{1}”使用了相同的快捷键。", "“{0}”和“{1}”使用了相同的快速鍵。";
    ConflictSystem => "“{0}” conflicts with a macOS screenshot shortcut.", "“{0}”与 macOS 截图快捷键冲突。", "“{0}”與 macOS 截圖快速鍵沖突。";
    ConflictTaken => "{0} is already used by another app — choose a different shortcut for “{1}”.", "{0} 已被其他应用占用——请为“{1}”换一个快捷键。", "{0} 已被其他應用程式占用——請為“{1}”換一個快速鍵。";
    AreaSelection => "Area selection:", "区域选择：", "區域選擇：";
    ShowMagnifier => "Show magnifier", "显示放大镜", "顯示放大鏡";
    ShowCrosshair => "Show crosshair guides", "显示十字参考线", "顯示十字參考線";
    HighlightWindows => "Highlight windows on hover", "悬停时高亮窗口", "暫留時醒目顯示視窗";
    WindowCaptureLabel => "Window capture:", "窗口截图：", "視窗截圖：";
    IncludeShadow => "Include window shadow", "包含窗口阴影", "包含視窗陰影";
    ResolutionLabel => "Resolution:", "分辨率：", "分辨率：";
    SaveRetina => "Save at Retina (native) scale", "以 Retina（原生）分辨率保存", "以 Retina（原生）分辨率儲存";
    CaptureNote => "Cropped from the frozen screen at native resolution.", "区域截图从冻结的屏幕画面中按原生分辨率裁剪。", "區域截圖從凍結的螢幕畫面中按原生分辨率裁切。";
    TextRecognitionLabel => "Capture Text:", "识别文字：", "辨識文字：";
    TextActionsPanel => "Show actions panel after Capture Text", "识别文字后显示操作面板", "辨識文字後顯示操作面板";
    TextRecognitionNote => "English, Chinese (Simp. & Trad.) and Japanese.", "支持识别英文、简体中文、繁体中文和日文。", "支援辨識英文、簡體中文、繁體中文和日文。";
    OcrRulesEdit => "OCR Correction Rules…", "OCR 纠错规则…", "OCR 糾錯規則…";
    OcrRulesHint => "Preview changes before copying plain text from Capture Text or History.", "从识别文字或历史记录复制纯文本时，先预览纠错结果。", "從辨識文字或歷史記錄複製純文字時，先預覽糾錯結果。";
    OcrRulesTitle => "OCR Correction Rules", "OCR 纠错规则", "OCR 糾錯規則";
    OcrRulesInstructions => "Enabled rules run from top to bottom. Matches are literal and case-sensitive. Leave Replace blank to delete matches. Save to apply all edits.", "启用的规则从上到下依次执行，按字面匹配并区分大小写。替换内容留空可删除匹配文字。保存后所有修改生效。", "啟用的規則從上到下依序執行，按字面比對並區分大小寫。取代內容留空可刪除符合的文字。儲存後所有修改生效。";
    OcrRulesEmpty => "No rules yet. Add a rule to start correcting copies.", "还没有规则。添加规则后即可在复制时纠错。", "還沒有規則。新增規則後即可在複製時糾錯。";
    OcrRulesAdd => "Add Rule", "添加规则", "新增規則";
    OcrRulesOn => "On", "启用", "啟用";
    OcrRulesFind => "Find", "查找", "尋找";
    OcrRulesReplace => "Replace", "替换", "取代";
    OcrRulesUp => "Move up", "上移", "上移";
    OcrRulesDown => "Move down", "下移", "下移";
    OcrRulesInvalid => "Check row {0}. Find must contain text and differ from Replace. Use one line per field, up to {1} characters.", "请检查第 {0} 行。查找内容不能为空或与替换内容相同。每个字段限单行，最多 {1} 个字符。", "請檢查第 {0} 列。尋找內容不可空白或與取代內容相同。每個欄位限單行，最多 {1} 個字元。";
    OcrRulesDuplicate => "Rows {0} and {1} have the same Find text. Edit or delete one.", "第 {0} 行与第 {1} 行的查找内容重复，请修改或删除其中一条。", "第 {0} 列與第 {1} 列的尋找內容重複，請修改或刪除其中一條。";
    OcrRulesFull => "You can save up to {0} rules.", "最多可保存 {0} 条规则。", "最多可儲存 {0} 條規則。";
    OcrRulesReadFailed => "Couldn’t read ocr-rules.json. Check the file and its permissions. Your rules were left untouched.", "无法读取 ocr-rules.json。请检查文件和权限。原规则未改动。", "無法讀取 ocr-rules.json。請檢查檔案和權限。原規則未更動。";
    OcrRulesSaveFailed => "Couldn’t save the rules. Check the settings folder and try again.", "规则保存失败。请检查设置目录后重试。", "規則儲存失敗。請檢查設定目錄後再試。";
    OcrRulesChanged => "The rules changed while you were editing. Reopen the table to review the latest version. No changes were saved.", "编辑期间规则已更改。请重新打开规则表查看最新版本。本次修改未保存。", "編輯期間規則已變更。請重新開啟規則表檢視最新版本。本次修改未儲存。";
    OcrRulesTooLarge => "The text or a replacement exceeds the 1 MiB preview limit. Only the original can be copied.", "文字或替换结果超过 1 MiB 预览上限，只能复制原文。", "文字或取代結果超過 1 MiB 預覽上限，只能複製原文。";
    OcrRulesPreview => "Review OCR Corrections", "预览 OCR 纠错", "預覽 OCR 糾錯";
    OcrRulesCounts => "Rules matched {0} · Replacements {1} · Lines changed {2}", "命中 {0} 条规则 · 替换 {1} 次 · 改动 {2} 行", "符合 {0} 條規則 · 取代 {1} 次 · 變更 {2} 行";
    OcrRulesLegend => "− Original    + Corrected    ·    Only changed lines are shown.", "− 原文    + 纠错后    ·    仅显示改动行。", "− 原文    + 糾錯後    ·    僅顯示變更行。";
    OcrRulesUnchanged => "The final text is unchanged.", "最终文字没有变化。", "最終文字沒有變化。";
    OcrRulesBlank => "The result is blank. Only the original can be copied.", "纠错后文字为空，只能复制原文。", "糾錯後文字為空，只能複製原文。";
    OcrRulesOriginal => "Copy Original", "复制原文", "複製原文";
    OcrRulesApply => "Copy Corrected", "复制纠错结果", "複製糾錯結果";
    OcrRulesCopied => "Corrected copy on clipboard · Showing original", "已复制纠错结果 · 当前显示原文", "已複製糾錯結果 · 目前顯示原文";
    FrameRate => "Frame rate:", "帧率：", "畫格率：";
    Fps30 => "30 fps", "30 帧/秒", "30 畫格/秒";
    Fps60 => "60 fps", "60 帧/秒", "60 畫格/秒";
    VideoFormat => "Video format:", "视频格式：", "影片格式：";
    H264 => "H.264 (most compatible)", "H.264（兼容性最好）", "H.264（兼容性最好）";
    Hevc => "HEVC (smaller files)", "HEVC（文件更小）", "HEVC（檔案更小）";
    Countdown => "Countdown:", "倒计时：", "倒計時：";
    Off => "Off", "关闭", "關閉";
    Include => "Include:", "包含：", "包含：";
    MousePointer => "Mouse pointer", "鼠标指针", "滑鼠指針";
    SystemAudio => "System audio", "系统声音", "系統音效";
    Microphone => "Microphone", "麦克风", "麥克風";
    MicrophoneNote => "Lumora asks for microphone access on first use.", "首次使用麦克风录制时，Lumora 会请求麦克风权限。", "首次使用麥克風錄製時，Lumora 會請求麥克風權限。";
    MicrophoneDevice => "Microphone device:", "麦克风设备：", "麥克風設備：";
    MicrophoneDefault => "System default", "系统默认设备", "系統預設裝置";
    ShowClicks => "Click ripples", "点击涟漪效果", "點擊漣漪效果";
    KeystrokeHud => "Keystrokes (shortcuts and special keys)", "按键提示（快捷键与特殊键）", "按鍵提示（快速鍵與特殊鍵）";
    KeystrokePosition => "Keystroke position:", "按键位置：", "按鍵位置：";
    PositionBottomCenter => "Bottom center", "底部居中", "底部置中";
    PositionBottomLeft => "Bottom left", "左下角", "左下角";
    PositionBottomRight => "Bottom right", "右下角", "右下角";
    PositionTopCenter => "Top center", "顶部居中", "頂部置中";
    KeystrokeHudNote => "Shows shortcuts like ⌘⇧4 and keys like ↩ or ⌫ in the video; plain typing is never shown. Needs Input Monitoring permission.", "在视频中显示 ⌘⇧4 等快捷键和 ↩、⌫ 等按键，普通输入的文字永不显示。需要“输入监控”权限。", "在影片中顯示 ⌘⇧4 等快速鍵和 ↩、⌫ 等按鍵，普通輸入的文字永不顯示。需要“輸入監控”權限。";
    ToastKeystrokesUnavailable => "Recording without keystrokes", "本次录制不显示按键", "本次錄製不顯示按鍵";
    KeystrokesAccessDetail => "Allow Lumora in System Settings → Privacy & Security → Input Monitoring, then start a new recording.", "请在“系统设置 → 隐私与安全性 → 输入监控”中允许 Lumora，然后重新开始录制。", "請在“系統設定 → 隱私權與安全性 → 輸入監控”中允許 Lumora，然後重新開始錄製。";
    Visualize => "Show:", "显示：", "顯示：";
    ToastMicUnavailable => "Recording without microphone", "本次录制不含麦克风声音", "本次錄製不含麥克風聲音";
    ErrMicPermission => "Allow Lumora in System Settings › Privacy & Security › Microphone.", "请在“系统设置 › 隐私与安全性 › 麦克风”中允许 Lumora。", "請在“系統設定 › 隱私權與安全性 › 麥克風”中允許 Lumora。";
    ErrRecordingAudioUnavailable => "Couldn’t add an audio track. Check your recording settings and try again.", "无法添加音轨。请检查录屏设置后重试。", "無法加入音軌。請檢查錄影設定後再試一次。";
    ErrRecordingStalled => "Recording didn’t start. Try again or check Screen Recording permission.", "录屏未能启动。请重试或检查“屏幕录制”权限。", "錄影未能啟動。請再試一次或檢查「螢幕錄製」權限。";
    ErrRecordingFinalizeStalled => "The recording took too long to finish. Try again, or check the saved file in Finder.", "录屏收尾时间过长。请重试，或在访达中检查已保存的文件。", "錄影收尾時間過長。請重試，或在訪達中檢查已儲存的檔案。";
    ToastRecordingPartial => "Recording ended early", "录制提前结束", "錄製提前結束";
    ToastRecordingPartialDetail => "The portion recorded before the interruption was saved.", "已保存中断前录制的内容。", "已儲存中斷前錄製的內容。";

    // -- annotation editor --------------------------------------------------------
    EditorTitle => "Annotate — {0}", "标注 — {0}", "標注 — {0}";
    ToolSelect => "Select (V)", "选择（V）", "選擇（V）";
    ToolArrow => "Arrow (A)", "箭头（A）", "箭頭（A）";
    ToolRect => "Rectangle (R)", "矩形（R）", "矩形（R）";
    ToolEllipse => "Ellipse (O)", "椭圆（O）", "橢圓（O）";
    ToolLine => "Line (L)", "直线（L）", "直線（L）";
    ToolPen => "Pen (P)", "画笔（P）", "畫筆（P）";
    ToolHighlighter => "Highlighter (H)", "荧光笔（H）", "熒光筆（H）";
    ToolText => "Text (T)", "文字（T）", "文字（T）";
    ToolStep => "Numbered Step (N)", "序号（N）", "序號（N）";
    ToolRedact => "Pixelate / Blur (B)", "马赛克 / 模糊（B）", "馬賽克 / 模糊（B）";
    ToolSpotlight => "Spotlight (S)", "聚光灯（S）", "聚光燈（S）";
    ToolCrop => "Crop (C)", "裁剪（C）", "裁切（C）";
    OptionCurved => "Curved", "弯曲", "彎曲";
    OptionRounded => "Rounded", "圆角", "圓角";
    OptionBackground => "Background", "背景", "背景";
    OptionPixelate => "Pixelate", "马赛克", "馬賽克";
    OptionBlur => "Blur", "模糊", "模糊";
    CustomColor => "Custom Colour…", "自定义颜色…", "自定義顏色…";
    StrokeThin => "Thin (1)", "细（1）", "細（1）";
    StrokeMedium => "Medium (2)", "中（2）", "中（2）";
    StrokeThick => "Thick (3)", "粗（3）", "粗（3）";
    ToolbarOpacity => "Opacity", "不透明度", "不透明度";
    OpacityTip => "Opacity: {0}%", "不透明度：{0}%", "不透明度：{0}%";
    ShapeStyle => "Styles and Templates", "样式与模板", "樣式與範本";
    AnnotationTemplates => "Annotation Templates", "标注模板", "標註範本";
    TemplateArrow => "Red Arrow", "红色箭头", "紅色箭頭";
    TemplateBox => "Blue Rounded Box", "蓝色圆角框", "藍色圓角框";
    TemplateHighlighter => "Yellow Highlighter", "黄色荧光笔", "黃色螢光筆";
    TemplateMine => "My Template", "我的模板", "我的範本";
    TemplatePersonal => "Personal Templates", "个人模板", "個人範本";
    TemplateSearch => "Search by name", "按名称搜索", "依名稱搜尋";
    TemplateSearchHelp => "Enter part of a template name. Search ignores case and surrounding whitespace. Press Command-F in the editor to search with the keyboard.", "输入模板名称的一部分，搜索时忽略大小写和首尾空白。在编辑器中按 Command-F 可用键盘搜索。", "輸入範本名稱的一部分，搜尋時忽略大小寫和首尾空白。在編輯器中按 Command-F 可用鍵盤搜尋。";
    TemplateClearSearch => "Clear Search", "清除搜索", "清除搜尋";
    TemplateClearSearchHelp => "Clear the name search and keep the other filters and current selection.", "清除名称搜索，保留其他筛选条件和当前选择。", "清除名稱搜尋，保留其他篩選條件和目前的選取項目。";
    TemplateFilterByTool => "Filter by Tool", "按工具筛选", "依工具篩選";
    TemplateAllTools => "All Tools", "全部工具", "全部工具";
    TemplateShowAllTools => "Show All Tools", "显示全部工具", "顯示全部工具";
    TemplateLastUsed => "Last used", "上次使用", "上次使用";
    TemplateUsageAll => "All ({0})", "全部（{0}）", "全部（{0}）";
    TemplateUsageToday => "Today ({0})", "今天（{0}）", "今天（{0}）";
    TemplateUsageLast7Days => "Last 7 days ({0})", "最近 7 天（{0}）", "最近 7 天（{0}）";
    TemplateUsageEarlier => "Earlier ({0})", "更早（{0}）", "更早（{0}）";
    TemplateUsageHelp => "Filter by the last manual use. Last 7 days includes today. Choose All to include templates you’ve never used.", "按上次手动套用的时间筛选。最近 7 天包含今天。选择“全部”可查看从未套用的模板。", "依上次手動套用的時間篩選。最近 7 天包含今天。選擇「全部」可查看從未套用的範本。";
    TemplateNoUsageMatches => "No matching templates in this time range", "此时段没有匹配的模板", "此時段沒有符合的範本";
    TemplatePinnedOnly => "Pinned Only", "仅看置顶", "僅看置頂";
    TemplatePinnedOnlyHelp => "Show only pinned templates that match the other filters.", "只显示符合其他筛选条件的置顶模板。", "只顯示符合其他篩選條件的置頂範本。";
    TemplateClearFilters => "Clear Filters", "清除筛选", "清除篩選";
    TemplateClearFiltersHelp => "Clear the search, show all tools and time ranges, and turn off Pinned Only in this window.", "清空当前窗口的搜索词，显示全部工具和时间范围，并关闭“仅看置顶”。", "清空目前視窗的搜尋字詞，顯示全部工具和時間範圍，並關閉「僅看置頂」。";
    TemplateResultCount => "Showing {0} of {1}", "显示 {0} 个，共 {1} 个", "顯示 {0} 個，共 {1} 個";
    TemplateNoToolMatches => "No matching templates for this tool", "此工具没有匹配的模板", "此工具沒有符合的範本";
    TemplateNoPinnedMatches => "No matching pinned templates", "没有匹配的置顶模板", "沒有符合的置頂範本";
    TemplateShowResults => "Show Templates", "显示模板", "顯示範本";
    TemplateSortBy => "Sort By", "排序方式", "排序方式";
    TemplateSortOriginal => "Original Order", "原顺序", "原順序";
    TemplateSortName => "Name A-Z", "名称 A-Z", "名稱 A-Z";
    TemplateSortRecent => "Recently Used", "最近使用", "最近使用";
    TemplateSortMostUsed => "Most Used", "使用最多", "使用最多";
    TemplateUseCount => "Used {0}×", "已使用 {0} 次", "已使用 {0} 次";
    TemplatePinned => "Pinned", "已置顶", "已置頂";
    TemplateUnpinned => "Other Templates", "普通模板", "一般範本";
    TemplateEmpty => "No personal templates yet", "尚未保存个人模板", "尚未儲存個人範本";
    TemplateDefault => "Default", "默认", "預設";
    TemplateSetDefault => "Set Default Template…", "设置默认模板…", "設定預設範本…";
    TemplateDefaultPrompt => "Which template should new editor windows start with?", "新打开的编辑器窗口默认使用哪个模板？", "新開啟的編輯器視窗要使用哪個預設範本？";
    TemplateCurrentDefault => "The current default is “{0}”.", "当前默认模板是「{0}」。", "目前的預設範本是「{0}」。";
    TemplateConfirmDefault => "Set as Default", "设为默认", "設為預設";
    TemplateClearDefault => "Clear Default Template", "取消默认模板", "取消預設範本";
    TemplateNoMatches => "No matching templates", "没有匹配的模板", "沒有符合的範本";
    TemplateSizeOpacity => "{0} pt · {1}% opacity", "{0} 磅 · 不透明度 {1}%", "{0} 點 · 不透明度 {1}%";
    TemplateSave => "Save New Template…", "保存新模板…", "儲存新範本…";
    TemplateDuplicate => "Duplicate “{0}”", "复制一份「{0}」", "複製一份「{0}」";
    TemplateDuplicateHelp => "Copy the tool and style. The copy starts unpinned with zero uses.", "保留工具和样式。副本未置顶，使用次数从 0 开始。", "保留工具和樣式。副本未置頂，使用次數從 0 開始。";
    TemplateMenuStale => "This template menu is out of date", "模板菜单已过期", "範本選單已過期";
    TemplateMenuStaleHint => "No changes were saved. Reopen Personal Templates and try again.", "未保存更改。请重新打开「个人模板」再试。", "未儲存變更。請重新開啟「個人範本」再試。";
    TemplateLimit => "You’ve reached the limit of {0} personal templates", "个人模板已达上限（{0} 个）", "個人範本已達上限（{0} 個）";
    TemplateLimitHint => "Delete a personal template to make room for a new one or a copy.", "请先删除一个个人模板，再新建或复制模板。", "請先刪除一個個人範本，再新增或複製範本。";
    TemplateLimitOK => "OK", "好", "好";
    TemplateReplace => "Replace Template…", "替换模板…", "取代範本…";
    TemplateRename => "Rename Template…", "重命名模板…", "重新命名範本…";
    TemplateRenameNamed => "Rename “{0}”…", "重命名「{0}」…", "重新命名「{0}」…";
    TemplateRenameTitle => "Rename “{0}”", "重命名「{0}」", "重新命名「{0}」";
    TemplateRenameHint => "Enter a unique name of up to {0} characters. You can change just the capitalization.", "请输入不重复的名称，最多 {0} 个字符。可以只改大小写。", "請輸入不重複的名稱，最多 {0} 個字元。可以只改大小寫。";
    TemplateRemove => "Delete Template…", "删除模板…", "刪除範本…";
    TemplateName => "Template Name", "模板名称", "範本名稱";
    TemplateNameHint => "Choose a unique name (up to {0} characters). You can save up to {1} personal templates.", "请使用不重复的名称，最多 {0} 个字符。个人模板上限为 {1} 个。", "請使用不重複的名稱，最多 {0} 個字元。個人範本上限為 {1} 個。";
    TemplateNameTaken => "A template named “{0}” already exists. Names must be unique regardless of case.", "已有模板「{0}」。请换一个名称，大小写不同也算重名。", "已有範本「{0}」。請改用其他名稱，大小寫不同也視為同名。";
    TemplateNameInvalid => "Use one line with at least one visible character and up to {0} characters in total.", "名称不能换行，须含可见字符，最多 {0} 个字符。", "名稱不能換行，須含可見字元，最多 {0} 個字元。";
    TemplateReplacePrompt => "Which template should use the current tool and style?", "要用当前工具和样式替换哪个模板？", "要用目前工具和樣式取代哪個範本？";
    TemplateRenamePrompt => "Which template do you want to rename?", "要重命名哪个模板？", "要重新命名哪個範本？";
    TemplateDeletePrompt => "Which template do you want to delete?", "要删除哪个模板？", "要刪除哪個範本？";
    TemplateConfirmReplace => "Replace", "替换", "取代";
    TemplateConfirmRename => "Rename", "重命名", "重新命名";
    TemplateDefaultSet => "Default template set for new editor windows", "已为新编辑器窗口设置默认模板", "已為新編輯器視窗設定預設範本";
    TemplateDefaultCleared => "Default template cleared", "已取消默认模板", "已取消預設範本";
    TemplateSaved => "Annotation template saved", "已保存标注模板", "已儲存標註範本";
    TemplateRemoved => "Annotation template deleted", "已删除标注模板", "已刪除標註範本";
    TemplateStoreFailed => "Couldn’t update the annotation template", "无法更新标注模板", "無法更新標註範本";
    TemplateExported => "Annotation templates exported", "已导出标注模板", "已匯出標註範本";
    TemplateExportFailed => "Couldn’t export annotation templates", "无法导出标注模板", "無法匯出標註範本";
    TemplateImported => "Imported {0} templates, skipped {1}", "已导入 {0} 个模板，跳过 {1} 个", "已匯入 {0} 個範本，略過 {1} 個";
    TemplateImportSkipped => "{0} invalid · {1} over the limit of {2}", "无效 {0} 个 · 超出 {2} 个上限的有 {1} 个", "無效 {0} 個 · 超過 {2} 個上限的有 {1} 個";
    TemplateImportFailedHint => "No changes were saved. Choose an exported JSON file and check its version and your write permissions.", "未保存更改。请选择已导出的 JSON 文件，并检查文件版本和写入权限。", "未儲存變更。請選擇已匯出的 JSON 檔案，並檢查檔案版本和寫入權限。";
    TemplateExportLocalFile => "Choose a different file to keep your local template history.", "请选择其他文件，以保留本机模板使用记录。", "請選擇其他檔案，以保留本機範本使用記錄。";
    TemplateExportHelp => "Save all personal templates as JSON without the default choice, pins, usage history or sort order.", "将所有个人模板导出为 JSON，不含默认选择、置顶状态、使用记录和排序偏好。", "將所有個人範本匯出為 JSON，不含預設選擇、置頂狀態、使用記錄和排序偏好。";
    TemplateImportHelp => "Preview all templates in a JSON file. Skip matching names or rename them before saving.", "预览 JSON 文件中的全部模板，选择跳过或重命名同名模板后保存。", "預覽 JSON 檔案中的全部範本，選擇略過或重新命名同名範本後儲存。";
    TemplateExportEmpty => "No personal templates to export. Save a style first.", "没有可导出的个人模板，请先保存样式。", "沒有可匯出的個人範本，請先儲存樣式。";
    TemplateImportEmpty => "This file contains no templates. Nothing was imported.", "文件中没有模板，未导入任何内容。", "檔案中沒有範本，未匯入任何內容。";
    TemplateReview => "Review Template Import", "预览模板导入", "預覽範本匯入";
    TemplateConflict => "{0} (name conflict)", "{0}（同名）", "{0}（同名）";
    TemplateConfirm => "Import", "确认导入", "確認匯入";
    TemplateSkip => "Skip Matching Names", "跳过同名模板", "略過同名範本";
    TemplateNumber => "Rename Matching Templates", "重命名同名模板", "重新命名同名範本";
    TemplateNoSpace => "The library holds {0} templates. Free up space to import this list.", "模板库上限为 {0} 个，请先腾出空间再导入这份列表。", "範本庫上限為 {0} 個，請先騰出空間再匯入這份清單。";
    TemplateSkipOnly => "Only skipping matching names fits the limit of {0} templates.", "模板上限为 {0} 个，只能选择跳过同名模板。", "範本上限為 {0} 個，只能選擇略過同名範本。";
    TemplateImportFailed => "Couldn’t import annotation templates", "无法导入标注模板", "無法匯入標註範本";
    TemplateExport => "Export Templates…", "导出模板…", "匯出範本…";
    TemplateImport => "Import Templates…", "导入模板…", "匯入範本…";
    TemplatePin => "Pin “{0}”", "置顶「{0}」", "置頂「{0}」";
    TemplateUnpin => "Unpin “{0}”", "取消置顶「{0}」", "取消置頂「{0}」";
    SectionFill => "Fill", "填充", "填色";
    FillNone => "No Fill", "无填充", "無填色";
    FillSolid => "Solid", "实心", "實心";
    FillTranslucent => "Translucent", "半透明", "半透明";
    SectionHeads => "Arrowheads", "箭头样式", "箭頭樣式";
    HeadsNone => "None", "无箭头", "無箭頭";
    HeadsFilled => "Filled", "实心箭头", "實心箭頭";
    HeadsOpen => "Open", "开口箭头", "開口箭頭";
    HeadsBoth => "Both Ends", "双向箭头", "雙向箭頭";
    SectionLine => "Line", "线条", "線條";
    DashSolid => "Solid Line", "实线", "實線";
    DashDashed => "Dashed", "虚线", "虛線";
    DashDotted => "Dotted", "点线", "點線";
    Undo => "Undo (⌘Z)", "撤销（⌘Z）", "復原（⌘Z）";
    Redo => "Redo (⇧⌘Z)", "重做（⇧⌘Z）", "重做（⇧⌘Z）";
    CopyImage => "Copy (⌘C)", "拷贝（⌘C）", "複製（⌘C）";
    ReviewTitle => "Review Comments", "审阅评论", "審閱留言";
    ReviewHelp => "Click the original to comment. Shift-click to overlap pins. Select a comment to locate it.", "点击原图添加评论。按住 Shift 点击可叠放图钉。选择评论定位图钉。", "按一下原圖新增留言。按住 Shift 點按可重疊圖釘。選取留言定位圖釘。";
    ReviewEmpty => "No comments yet. Click anywhere on the image to start a discussion.", "暂无评论。点击图片上的任意位置发起讨论。", "尚無留言。按一下圖片上的任意位置開始討論。";
    ReviewOrigin => "Positions are in points from the top left of the original image.", "位置以原图左上角为原点，单位为点。", "位置以原圖左上角為原點，單位為點。";
    ReviewPosition => "Position ({0}, {1})", "位置（{0}，{1}）", "位置（{0}，{1}）";
    ReviewOpen => "Open", "未解决", "未解決";
    ReviewResolved => "Resolved", "已解决", "已解決";
    ReviewResolve => "Resolve", "标记已解决", "標記已解決";
    ReviewReopen => "Reopen", "重新打开", "重新開啟";
    ReviewReply => "Reply…", "回复…", "回覆…";
    ReviewAdd => "Add Comment", "添加评论", "新增留言";
    ReviewSend => "Post Reply", "发送回复", "送出回覆";
    ReviewAuthor => "Author (optional)", "作者（可选）", "作者（選填）";
    ReviewAnonymous => "Anonymous", "匿名", "匿名";
    ReviewBody => "Comment", "评论内容", "留言內容";
    ReviewInvalid => "Enter 1–4096 characters. The optional author name can have up to 80 characters on one line.", "请输入 1 至 4096 个字符。作者可留空，限一行，最多 80 个字符。", "請輸入 1 至 4096 個字元。作者可留空，限一行，最多 80 個字元。";
    ReviewFull => "This document has reached its review limit of 999 pins or 2048 messages.", "本文档已达到 999 个图钉或 2048 条消息的审阅上限。", "此文件已達 999 個圖釘或 2048 則訊息的審閱上限。";
    ReviewChanged => "The document changed. Check the selected pin and try again.", "文档已更改，请核对所选图钉后重试。", "文件已變更，請核對所選圖釘後再試。";
    ReviewBusy => "Finish the current edit or crop before reviewing.", "请先完成当前编辑或裁剪再审阅。", "請先完成目前的編輯或裁切再審閱。";
    ReviewExport => "Export Markdown…", "导出 Markdown…", "匯出 Markdown…";
    ReviewFile => "review.md", "审阅清单.md", "審閱清單.md";
    ReviewExported => "Review checklist exported", "审阅清单已导出", "審閱清單已匯出";
    ReviewFailed => "Could not export the review checklist.", "无法导出审阅清单。", "無法匯出審閱清單。";
    ReviewCount => "{0} open · {1} resolved", "未解决 {0} · 已解决 {1}", "未解決 {0} · 已解決 {1}";
    ReviewClose => "Close", "关闭", "關閉";
    LayersTitle => "Annotation Layers…", "标注图层…", "標註圖層…";
    LayersHeading => "Annotation layers", "标注图层", "標註圖層";
    LayersHelp => "Frontmost first. Changes apply immediately. Hidden layers, including redactions, are excluded from copies and exports.", "最上层排在首行，更改立即生效。复制和导出时会忽略隐藏图层，包括打码图层。", "最上層排在首行，變更立即生效。複製和匯出時會忽略隱藏圖層，包括遮蔽圖層。";
    LayersEmpty => "There are no annotations on this capture.", "当前截图上没有标注。", "目前截圖上沒有標註。";
    LayersBusy => "The editor changed or is busy. Finish the current edit and reopen Layers.", "编辑器已变化或正在忙碌，请完成当前编辑后重新打开图层。", "編輯器已變更或正在忙碌，請完成目前編輯後重新開啟圖層。";
    LayersRange => "Layers {0}–{1} of {2}", "第 {0}–{1} 层，共 {2} 层", "第 {0}–{1} 層，共 {2} 層";
    LayersPrevious => "Previous", "上一页", "上一頁";
    LayersNext => "Next", "下一页", "下一頁";
    LayersShow => "Show", "显示", "顯示";
    LayersHide => "Hide", "隐藏", "隱藏";
    LayersLock => "Lock", "锁定", "鎖定";
    LayersUnlock => "Unlock", "解锁", "解鎖";
    LayersLocked => "Unlock this layer before editing, reordering or deleting it.", "请先解锁该图层，再编辑、调序或删除。", "請先解鎖此圖層，再編輯、調整順序或刪除。";
    LayersRaise => "Move up", "上移一层", "上移一層";
    LayersLower => "Move down", "下移一层", "下移一層";
    LayersRename => "Rename…", "重命名…", "重新命名…";
    LayersRenameHelp => "Enter a name for {0}. Leave it blank to restore the default name.", "为「{0}」输入名称。留空可恢复默认名称。", "為「{0}」輸入名稱。留空可還原預設名稱。";
    LayersInvalid => "Use a single line of up to {0} characters.", "请输入不超过 {0} 个字符的单行名称。", "請輸入不超過 {0} 個字元的單行名稱。";
    LayersCheck => "Select for arrangement or deletion", "勾选以排列或删除", "勾選以排列或刪除";
    ArrangeHelp => "Check visible, unlocked layers across pages. Align two or more to their combined bounds, or space three or more evenly between the outer layers.", "跨页勾选可见且未锁定的图层。至少两层按整体边界对齐，至少三层可固定两端并等距分布。", "跨頁勾選可見且未鎖定的圖層。至少兩層按整體邊界對齊，至少三層可固定兩端並等距分佈。";
    ArrangeLeft => "Align Left", "左对齐", "靠左對齊";
    ArrangeCenterX => "Center Horiz.", "水平居中", "水平置中";
    ArrangeRight => "Align Right", "右对齐", "靠右對齊";
    ArrangeTop => "Align Top", "顶部对齐", "靠上對齊";
    ArrangeCenterY => "Center Vert.", "垂直居中", "垂直置中";
    ArrangeBottom => "Align Bottom", "底部对齐", "靠下對齊";
    ArrangeSpaceX => "Space Horiz.", "水平等距分布", "水平等距分佈";
    ArrangeSpaceY => "Space Vert.", "垂直等距分布", "垂直等距分佈";
    ArrangeSnap => "Snap Checked", "勾选项吸附到网格", "勾選項吸附至格線";
    ArrangeSelection => "Check at least one visible, unlocked layer to snap, two to align or three to distribute.", "请勾选可见且未锁定的图层。吸附至少一层，对齐至少两层，分布至少三层。", "請勾選可見且未鎖定的圖層。吸附至少一層，對齊至少兩層，分佈至少三層。";
    GridOn => "Grid Snap On ✓", "网格吸附已开启 ✓", "格線吸附已開啟 ✓";
    GridOff => "Grid Snap Off", "网格吸附已关闭", "格線吸附已關閉";
    GridSpacing => "Spacing…", "设置间距…", "設定間距…";
    GridValue => "{0} pt", "{0} 点", "{0} 點";
    GridHelp => "Enter a whole number from 1 to {0} in document points. Grid snapping applies to drawing and dragging in this editor. Snap Checked works even when automatic snapping is off.", "请输入 1 到 {0} 之间的整数，单位为文档点。网格吸附适用于当前编辑器的绘制与拖动，关闭自动吸附后仍可手动吸附勾选项。", "請輸入 1 到 {0} 之間的整數，單位為文件點。格線吸附適用於目前編輯器的繪製與拖曳，關閉自動吸附後仍可手動吸附勾選項。";
    GridInvalid => "Invalid spacing.", "间距无效。", "間距無效。";
    LayersDelete => "Delete Checked…", "删除勾选图层…", "刪除勾選圖層…";
    LayersSelect => "Check one or more unlocked layers to delete.", "请勾选一个或多个未锁定图层进行删除。", "請勾選一個或多個未鎖定圖層進行刪除。";
    LayersConfirm => "Delete the checked layers across all pages ({0})? You can undo this as one edit.", "删除所有页面勾选的 {0} 个图层？可以一次撤销。", "刪除所有頁面勾選的 {0} 個圖層？可以一次復原。";
    LayersRemove => "Delete Layers", "删除图层", "刪除圖層";
    LayersDone => "Done", "完成", "完成";
    LayersVersion => "Hidden {0} · Locked {1}", "隐藏 {0} · 锁定 {1}", "隱藏 {0} · 鎖定 {1}";
    VersionsTitle => "Annotation Versions…", "标注版本历史…", "標註版本記錄…";
    VersionsHelp => "Choose a save to compare with the original image. Newest first. Times are in UTC.", "选择一个保存版本与原图对比。最新版本在前，时间为 UTC。", "選擇一個儲存版本與原圖比較。最新版本在前，時間為 UTC。";
    VersionsRow => "v{0} · {1} · {2} layers · {3} strokes", "v{0} · {1} · {2} 个图层 · {3} 笔", "v{0} · {1} · {2} 個圖層 · {3} 筆";
    VersionsCropped => "Cropped", "已裁剪", "已裁切";
    VersionsLegacy => "Earlier document", "旧版文档", "舊版文件";
    VersionsCompare => "Compare", "对比", "比較";
    VersionsOriginal => "Original image", "原图", "原圖";
    VersionsAnnotated => "Saved annotations", "已保存的标注", "已儲存的標註";
    VersionsBack => "Back to Versions", "返回版本列表", "返回版本列表";
    VersionsRestore => "Restore Version", "恢复此版本", "還原此版本";
    VersionsWarning => "Restoring replaces the editor’s layers and crop. Press ⌘Z to undo. Saving keeps a new version.", "恢复将替换编辑器中的图层和裁剪区域。按 ⌘Z 可撤销，保存会生成新版本。", "還原會取代編輯器中的圖層和裁切範圍。按 ⌘Z 可復原，儲存會建立新版本。";
    VersionsMatch => "The editor already matches this version.", "当前标注与此版本一致。", "目前標註與此版本一致。";
    VersionsNone => "No saved annotation versions. Save an editable .lumora document to keep versions.", "暂无标注版本。保存可编辑的 .lumora 文档即可保留版本。", "尚無標註版本。儲存可編輯的 .lumora 文件即可保留版本。";
    VersionsFailed => "Couldn’t compare this version. Check that the original document is available and unchanged.", "无法对比此版本。请检查原始文档是否可用且未被替换。", "無法比較此版本。請檢查原始文件是否可用且未被取代。";
    VersionsBusy => "Finish the current edit and reopen annotation versions.", "请完成当前编辑后重新打开标注版本历史。", "請完成目前的編輯後重新開啟標註版本記錄。";
    VersionsRestored => "Version restored in the editor. Press ⌘Z to undo.", "已在编辑器中恢复此版本，按 ⌘Z 可撤销。", "已在編輯器中還原此版本，按 ⌘Z 可復原。";
    SaveImage => "Save (⌘S)", "保存（⌘S）", "儲存（⌘S）";
    DragImage => "Drag to share", "拖出以分享", "拖出以分享";
    ApplyCrop => "Apply Crop (↩)", "应用裁剪（↩）", "應用程式裁切（↩）";
    ResetCrop => "Reset Crop", "重置裁剪", "重置裁切";

    // -- toasts -------------------------------------------------------------------
    ToastCopied => "Copied to clipboard", "已拷贝到剪贴板", "已複製到剪貼板";
    ToastSaved => "Saved", "已保存", "已儲存";
    ToastTextCopied => "Text copied", "文字已拷贝", "文字已複製";
    RecognizingText => "Recognizing text on this Mac…", "正在本机识别文字…", "正在這部 Mac 上辨識文字…";
    RecognitionTimedOut => "Recognition timed out. Try a smaller area.", "识别超时，请缩小选区后重试。", "辨識逾時，請縮小選取範圍後重試。";
    TextRecognitionRetry => "Select a smaller area with clear text and try again.", "请选择一小块文字清晰的区域重试。", "請選取一小塊文字清晰的區域再試一次。";
    TextCopyFailed => "Couldn’t copy text", "文字拷贝失败", "無法複製文字";
    TextCopyRetry => "Try Copy again in the text panel.", "请在文字面板中重新拷贝。", "請在文字面板中重新複製。";
    ToastNoText => "No text found", "未识别到文字", "未辨識到文字";
    ToastNoTextDetail => "Try a larger area or higher-contrast text.", "请尝试更大的区域或对比度更高的文字。", "請嘗試更大的區域或對比度更高的文字。";
    ToastCaptureFailed => "Capture failed", "截图失败", "截圖失敗";
    ToastSaveFailed => "Couldn’t save the file", "无法保存文件", "無法儲存檔案";
    ToastRecordingFailed => "Recording failed", "录制失败", "錄製失敗";
    ToastShortcutTaken => "Shortcut unavailable", "快捷键不可用", "快速鍵不可用";
    ToastShortcutTakenDetail => "{0} is used by another app. Choose another in Settings.", "{0} 已被其他应用占用，请在设置中更换。", "{0} 已被其他應用程式占用，請在設定中更換。";
    ToastTextFailed => "Text recognition failed", "文字识别失败", "文字辨識失敗";

    // -- beautify -----------------------------------------------------------------
    Beautify => "Beautify", "美化", "美化";
    BeautifyBackground => "Background", "背景", "背景";
    BeautifyPadding => "Padding", "内边距", "內距";
    BeautifyCornerRadius => "Corner radius", "圆角", "圓角";
    BeautifyShadow => "Shadow", "阴影", "陰影";
    BeautifyShadowBlur => "Shadow blur", "阴影模糊", "陰影模糊";
    BeautifyShadowOpacity => "Shadow opacity", "阴影浓度", "陰影濃度";
    BeautifyAutoBalance => "Auto-balance", "自动平衡", "自動平衡";
    BeautifyAspectRatio => "Aspect ratio", "宽高比", "寬高比";
    BeautifyAspectAuto => "Auto", "自动", "自動";
    BeautifyWindowChrome => "Window frame", "窗口外框", "視窗外框";
    BeautifyChromeLight => "Light", "浅色", "淺色";
    BeautifyChromeDark => "Dark", "深色", "深色";
    BeautifyNone => "None", "无", "無";
    BeautifySolid => "Solid colour", "纯色", "純色";
    BeautifyGradient => "Gradient", "渐变", "漸層";
    BeautifyImage => "Image…", "图片…", "圖片…";
    PresetSunset => "Sunset", "日落", "日落";
    PresetOcean => "Ocean", "海洋", "海洋";
    PresetAurora => "Aurora", "极光", "極光";
    PresetPeach => "Peach", "蜜桃", "蜜桃";
    PresetMint => "Mint", "薄荷", "薄荷";
    PresetGraphite => "Graphite", "石墨", "石墨";
    PresetLavender => "Lavender", "薰衣草", "薰衣草";
    PresetMidnight => "Midnight", "午夜", "午夜";

    // -- errors -------------------------------------------------------------------
    ErrPermission => "Lumora needs Screen Recording permission.", "Lumora 需要“屏幕录制”权限。", "Lumora 需要“螢幕錄製”權限。";
    ErrTargetGone => "The {0} to capture is no longer available.", "要截取的{0}已不可用。", "要擷取的{0}已不可用。";
    ErrNothing => "Nothing to capture.", "没有可截取的内容。", "沒有可擷取的內容。";
    ErrWrite => "Could not write {0}.", "无法写入 {0}。", "無法寫入 {0}。";
    ErrOpenDocument => "Couldn’t open “{0}”", "无法打开“{0}”", "無法開啟“{0}”";
    ErrDocumentDetail => "This Lumora document can’t be read: {0}", "无法读取此 Lumora 文档：{0}", "無法讀取此 Lumora 文檔：{0}";
    ErrDocumentImage => "the embedded image couldn’t be decoded", "无法解码内嵌的图像", "無法解碼內嵌的影像";
    TargetDisplay => "display", "显示器", "顯示器";
    TargetWindow => "window", "窗口", "視窗";

    // -- AI writing (v0.4) ----------------------------------------------------------
    AiMenu => "AI Writing", "AI 写作", "AI 寫作";
    AiProviderQwen => "Qwen (Alibaba Cloud)", "通义千问（阿里云）", "通義千問（阿裡雲）";
    AiProviderMoonshot => "Moonshot (Kimi)", "月之暗面（Kimi）", "月之暗面（Kimi）";
    AiProviderOllama => "Ollama (local)", "Ollama（本地）", "Ollama（本機）";
    AiProviderCustom => "Custom (OpenAI-compatible)", "自定义（OpenAI 兼容）", "自定義（OpenAI 兼容）";
    AiOutputAuto => "Match the screenshot", "跟随截图语言", "跟隨截圖語言";
    AiTaskCaption => "Write caption", "生成说明", "生成說明";
    AiTaskStepGuide => "Step guide", "生成步骤说明", "生成步驟說明";
    AiTaskAltText => "Alt text", "生成替代文本", "生成替代文本";
    AiTaskPolish => "Polish", "润色", "潤色";
    AiTaskTranslate => "Translate", "翻译", "翻譯";
    AiTaskSummarize => "Summarize", "总结", "總結";
    AiTaskExtractTable => "Extract table", "提取表格", "提取表格";
    AiTaskExtractCode => "Extract code", "提取代码", "提取代碼";
    AiTaskChecklist => "Checklist", "待办清单", "待辦清單";
    TextAsTable => "As Table", "转为表格", "轉為表格";
    TextAsCode => "As Code", "转为代码", "轉為代碼";
    TextResultTitle => "Recognised Text", "识别的文字", "辨識的文字";
    TextCopyCsv => "Copy as CSV", "拷贝为 CSV", "複製為 CSV";
    TextCopy => "Copy Text", "拷贝文字", "複製文字";
    TextAiOffHint => "Turn on AI writing in Settings → AI to use this.", "请在“设置 → AI”中开启 AI 写作后使用。", "請在“設定 → AI”中開啟 AI 寫作後使用。";
    TextLocalResult => "On-device result", "本地识别结果", "本機辨識結果";
    TextRefining => "Refining with AI…", "正在用 AI 优化…", "正在用 AI 優化…";
    TextAiKeptLocal => "AI failed; showing the on-device result. {0}", "AI 处理失败，显示本地结果。{0}", "AI 處理失敗，顯示本機結果。{0}";
    ToolbarMore => "More tools", "更多工具", "更多工具";
    ToolbarColor => "Color", "颜色", "顏色";
    ToolbarStroke => "Stroke", "线宽", "線寬";
    AiErrMissingKey => "Add an API key in Settings → AI.", "请在“设置 → AI”中添加 API 密钥。", "請在“設定 → AI”中添加 API 金鑰。";
    AiErrBadConfig => "Set a base URL and model in Settings → AI.", "请在“设置 → AI”中填写接口地址和模型。", "請在“設定 → AI”中填寫接口地址和模型。";
    AiErrEmptyInput => "There’s no text to work with. Add text or allow sending the image.", "没有可处理的文字。请添加文字，或允许发送图片。", "沒有可處理的文字。請添加文字，或允許發送圖片。";
    AiErrBadKey => "The API key was rejected. Check it in Settings → AI.", "API 密钥无效，请在“设置 → AI”中检查。", "API 金鑰無效，請在“設定 → AI”中檢查。";
    AiErrRateLimited => "Rate limit or quota reached. Try again later.", "已达到速率限制或额度上限，请稍后再试。", "已達到速率限制或額度上限，請稍後再試。";
    AiErrNotFound => "Model or endpoint not found. Check the base URL and model name.", "未找到模型或接口，请检查接口地址和模型名称。", "未找到模型或接口，請檢查接口地址和模型名稱。";
    AiErrServer => "The AI service had a problem (HTTP {0}). Try again later.", "AI 服务出现问题（HTTP {0}），请稍后再试。", "AI 服務出現問題（HTTP {0}），請稍後再試。";
    AiErrHttp => "The AI service returned HTTP {0}: {1}", "AI 服务返回 HTTP {0}：{1}", "AI 服務返回 HTTP {0}：{1}";
    AiErrTimeout => "The AI service took too long to respond.", "AI 服务响应超时。", "AI 服務響應逾時。";
    AiErrNetwork => "Couldn’t reach the AI service: {0}", "无法连接 AI 服务：{0}", "無法連線 AI 服務：{0}";
    AiErrBadResponse => "Unexpected response from the AI service: {0}", "AI 服务返回了无法识别的内容：{0}", "AI 服務返回了無法辨識的內容：{0}";
    AiErrCancelled => "Cancelled", "已取消", "已取消";
    AiErrKeychain => "Couldn’t access the Keychain: {0}", "无法访问钥匙串：{0}", "無法存取鑰匙串：{0}";
    AiEnableLabel => "AI writing:", "AI 写作：", "AI 寫作：";
    AiEnable => "Enable AI writing in the editor", "在编辑器中启用 AI 写作", "在編輯器中啟用 AI 寫作";
    AiProviderLabel => "Provider:", "服务商：", "服務提供者：";
    AiBaseUrl => "Base URL:", "接口地址：", "接口地址：";
    AiModel => "Model:", "模型：", "模型：";
    AiApiKey => "API key:", "API 密钥：", "API 金鑰：";
    AiKeyPlaceholder => "Stored in the macOS Keychain", "保存在 macOS 钥匙串中", "儲存在 macOS 鑰匙串中";
    AiNoKeyNeeded => "No key needed — leave it blank.", "无需密钥，留空即可。", "無需金鑰，留空即可。";
    AiKeyOptional => "Optional — only if your endpoint requires one.", "可选，仅在接口需要时填写。", "可選，僅在接口需要時填寫。";
    AiTemperature => "Temperature:", "温度：", "溫度：";
    AiOutputLanguage => "Output language:", "输出语言：", "輸出語言：";
    AiImageLabel => "Screenshot:", "截图：", "截圖：";
    AiSendImage => "Send screenshot image", "发送截图图片", "發送截圖圖片";
    AiVisionHint => "This model may not accept images.", "此模型可能不支持图片。", "此模型可能不支援圖片。";
    AiTutorialLabel => "Tutorials:", "教程：", "教學：";
    AiTutorialSteps => "Write steps with AI (text only)", "用 AI 撰写教程步骤（仅发送文字）", "用 AI 撰寫教學步驟（僅發送文字）";
    // -- tutorials ----------------------------------------------------------------
    MakeTutorialMenu => "Make Tutorial from Recording…", "从录屏生成教程…", "從錄影生成教學…";
    MakeTutorial => "Make Tutorial", "生成教程", "生成教學";
    TutorialVerbClick => "Click", "点击", "點擊";
    TutorialVerbDoubleClick => "Double-click", "双击", "雙擊";
    TutorialVerbRightClick => "Right-click", "右键点击", "右鍵點擊";
    TutorialStepOn => "{0} “{1}”", "{0}“{1}”", "{0}“{1}”";
    TutorialStepIn => "{0} in {1}", "在 {1} 中{0}", "在 {1} 中{0}";
    TutorialStepHere => "{0} here", "在此处{0}", "在此處{0}";
    TutorialInApp => "In {0}.", "位于 {0}。", "位於 {0}。";
    TutorialInAppWindow => "In {0} — {1}.", "位于 {0} — {1}。", "位於 {0} — {1}。";
    TutorialStepN => "Step {0}", "第 {0} 步", "第 {0} 步";
    TutorialHeading => "Step {0}: {1}", "第 {0} 步：{1}", "第 {0} 步：{1}";
    TutorialFooter => "Made with Lumora", "由 Lumora 生成", "由 Lumora 生成";
    TutorialWindowTitle => "Tutorial", "教程", "教學";
    TutorialExportMarkdown => "Export Markdown…", "导出 Markdown…", "匯出 Markdown…";
    TutorialExportHtml => "Export HTML…", "导出 HTML…", "匯出 HTML…";
    TutorialCopyMarkdown => "Copy Markdown", "拷贝 Markdown", "複製 Markdown";
    TutorialDeleteStep => "Delete Step", "删除步骤", "刪除步驟";
    TutorialTitlePlaceholder => "Step title", "步骤标题", "步驟標題";
    TutorialDetailPlaceholder => "Details (optional)", "说明（可选）", "說明（可選）";
    TutorialSummary => "{0} steps", "{0} 个步骤", "{0} 個步驟";
    TutorialSummaryAi => "{0} steps · written by AI", "{0} 个步骤 · 由 AI 撰写", "{0} 個步驟 · 由 AI 撰寫";
    ToastTutorialWorking => "Making tutorial…", "正在生成教程…", "正在生成教學…";
    ToastTutorialWriting => "Writing steps with AI…", "正在用 AI 撰写步骤…", "正在用 AI 撰寫步驟…";
    ToastTutorialReady => "Tutorial ready", "教程已生成", "教學已生成";
    ToastTutorialCapped => "Kept the first {0} steps", "仅保留前 {0} 个步骤", "僅保留前 {0} 個步驟";
    ToastTutorialFailed => "Couldn’t make tutorial", "无法生成教程", "無法生成教學";
    ToastTutorialNoClicks => "No clicks inside the recording", "录制区域内没有点击", "錄製區域內沒有點擊";
    ToastTutorialNoClicksDetail => "Tutorials are made from the clicks Lumora logged while recording.", "教程根据录制时记录的点击生成。", "教學根據錄製時記錄的點擊生成。";
    ToastTutorialNoLog => "This recording has no click log", "此录屏没有点击记录", "此錄影沒有點擊記錄";
    ToastTutorialNoLogDetail => "Only recordings made with Lumora 0.5 or later have one ({0}).", "只有 Lumora 0.5 及以上版本录制的视频才有（{0}）。", "僅有 Lumora 0.5 及以上版本錄製的影片才有（{0}）。";
    ToastTutorialAiFallback => "AI write-up failed; using basic titles", "AI 撰写失败，已使用基础标题", "AI 撰寫失敗，已使用基礎標題";
    ToastTutorialExported => "Tutorial exported", "教程已导出", "教學已匯出";
    ToastTutorialCopied => "Markdown copied", "已拷贝 Markdown", "已複製 Markdown";

    // -- subtitles ----------------------------------------------------------------
    TranscribeMenu => "Transcribe Recording…", "转写录屏…", "轉錄錄影…";
    CancelTranscribeMenu => "Cancel Transcription", "取消转写", "取消轉錄";
    MakeSubtitles => "Subtitles", "字幕", "字幕";
    TranscribeEngineLabel => "Speech recognition:", "语音识别：", "語音辨識：";
    TranscribeOnDevice => "On this Mac", "本机识别", "本機辨識";
    TranscribeCloud => "Cloud (AI provider)", "云端（AI 服务商）", "雲端（AI 服務提供者）";
    TranscribeLanguageLabel => "Spoken language:", "语音语言：", "語音語言：";
    TranscribeLanguageAuto => "Same as app", "跟随应用语言", "跟隨應用程式語言";
    TranscribeLanguageZh => "Chinese (Mandarin)", "中文（普通话）", "中文（國語）";
    TranscribeLanguageEn => "English", "英语", "英語";
    TranscribeAudioLabel => "Audio source:", "音频来源：", "音訊來源：";
    TranscribeAudioMic => "Microphone", "麦克风", "麥克風";
    TranscribeAudioSystem => "System audio", "系统声音", "系統音效";
    TranscribeAudioMixed => "Both (mixed)", "两者混合", "兩者混合";
    TranscribeCloudModel => "Cloud model:", "云端模型：", "雲端模型：";
    TranscribeStrict => "Never send audio to Apple servers", "绝不将音频发送到 Apple 服务器", "絕不將音訊發送到 Apple 服務器";
    TranscriptWindowTitle => "Subtitles", "字幕", "字幕";
    TranscriptExportSrt => "Export SRT…", "导出 SRT…", "匯出 SRT…";
    TranscriptExportVtt => "Export VTT…", "导出 VTT…", "匯出 VTT…";
    TranscriptCopyChapters => "Copy Chapters", "拷贝章节", "複製章節";
    TranscriptCopySummary => "Copy Summary", "拷贝摘要", "複製摘要";
    TranscriptSummaryHeading => "Summary", "摘要", "摘要";
    TranscriptChaptersHeading => "Chapters", "章节", "章節";
    TranscriptSegmentsHeading => "Transcript", "转写文本", "轉錄文本";
    TranscriptSummaryPlaceholder => "No summary", "暂无摘要", "目前沒有摘要";
    TranscriptInfo => "{0} segments", "{0} 段", "{0} 段";
    ToastTranscribeExporting => "Preparing audio…", "正在准备音频…", "正在準備音訊…";
    ToastTranscribeExportingDetail => "To cancel, choose Cancel Transcription in the menu bar.", "如需取消，请在菜单栏中选择“取消转写”。", "如需取消，請在選單列中選擇“取消轉錄”。";
    ToastTranscribeWorking => "Transcribing…", "正在转写…", "正在轉錄…";
    ToastTranscribeSummarizing => "Writing summary and chapters with AI…", "正在用 AI 撰写摘要和章节…", "正在用 AI 撰寫摘要和章節…";
    ToastTranscribeReady => "Subtitles ready", "字幕已生成", "字幕已生成";
    ToastTranscribeFailed => "Couldn’t transcribe the recording", "无法转写录屏", "無法轉錄錄影";
    ToastSpeechOnDeviceUnavailable => "On-device speech recognition isn’t available", "本机离线语音识别不可用", "本機離線語音辨識不可用";
    ToastTranscribeCancelled => "Transcription cancelled", "已取消转写", "已取消轉錄";
    ToastTranscribeNoSpeech => "No speech found in the recording", "录屏中没有识别到语音", "錄影中沒有辨識到語音";
    ToastTranscribeTooLarge => "The audio is too large to upload ({0} MB; the limit is 25 MB)", "音频过大，无法上传（{0} MB，上限为 25 MB）", "音訊過大，無法上傳（{0} MB，上限為 25 MB）";
    ToastTranscribeTooLargeDetail => "Switch Speech recognition to “On this Mac” in Settings → Recording.", "请在“设置 → 录制”中将语音识别切换为“本机识别”。", "請在“設定 → 錄製”中將語音辨識切換為“本機辨識”。";
    ToastTranscribeCloudOff => "Turn on AI in Settings → AI Writing to use cloud recognition", "请先在“设置 → AI 写作”中开启 AI 才能使用云端识别", "請先在“設定 → AI 寫作”中開啟 AI 才能使用雲端辨識";
    ToastTranscribeAiFallback => "AI summary failed; using basic chapters", "AI 摘要失败，已使用基础章节", "AI 摘要失敗，已使用基礎章節";
    ToastTranscribeExported => "Subtitles exported", "字幕已导出", "字幕已匯出";
    ToastChaptersCopied => "Chapters copied", "已拷贝章节", "已複製章節";
    ToastSummaryCopied => "Summary copied", "已拷贝摘要", "已複製摘要";
    ErrSpeechPermission => "Lumora needs Speech Recognition permission (System Settings → Privacy & Security → Speech Recognition).", "Lumora 需要语音识别权限（系统设置 → 隐私与安全性 → 语音识别）。", "Lumora 需要語音辨識權限（系統設定 → 隱私權與安全性 → 語音辨識）。";
    ErrSpeechUnavailable => "Speech recognition is unavailable: {0}", "语音识别不可用：{0}", "語音辨識不可用：{0}";
    ErrSpeechUnavailableStrict => "This Mac can’t recognize {0} without Apple’s servers. To transcribe, switch Speech recognition to “Cloud (AI provider)” in Settings → Recording, or turn off “Never send audio to Apple servers”.", "本机无法在不使用 Apple 服务器的情况下识别{0}。如需转写，请在“设置 → 录制”中将语音识别切换为“云端（AI 服务商）”，或关闭“绝不将音频发送到 Apple 服务器”。", "本機無法在不使用 Apple 服務器的情況下辨識{0}。如需轉錄，請在“設定 → 錄製”中將語音辨識切換為“雲端（AI 服務提供者）”，或關閉“絕不將音訊發送到 Apple 服務器”。";
    ErrSpeechLocaleUnsupported => "Apple Speech doesn’t support {0} on this Mac. Switch Speech recognition to “Cloud (AI provider)” in Settings → Recording.", "此 Mac 上的 Apple 语音识别不支持{0}。请在“设置 → 录制”中将语音识别切换为“云端（AI 服务商）”。", "此 Mac 上的 Apple 語音辨識不支援{0}。請在“設定 → 錄製”中將語音辨識切換為“雲端（AI 服務提供者）”。";
    ErrSpeechNotReady => "Apple Speech isn’t available right now. Check that Siri & Dictation is allowed in System Settings, or switch Speech recognition to “Cloud (AI provider)” in Settings → Recording.", "Apple 语音识别暂时不可用。请检查系统设置中是否允许 Siri 与听写，或在“设置 → 录制”中将语音识别切换为“云端（AI 服务商）”。", "Apple 語音辨識暫時不可用。請檢查系統設定中是否允許 Siri 與聽寫，或在“設定 → 錄製”中將語音辨識切換為“雲端（AI 服務提供者）”。";
    ErrReadAudio => "Couldn’t read the recording’s audio. Try again, or check that the recording still exists.", "无法读取录屏的音频。请重试，或确认录屏文件仍然存在。", "無法讀取錄影的音訊。請重試，或確認錄影檔案仍然存在。";
    ErrSpeech => "Speech recognition failed: {0}", "语音识别失败：{0}", "語音辨識失敗：{0}";
    ErrNoAudio => "The recording has no audio.", "此录屏没有音频。", "此錄影沒有音訊。";
    ErrCancelled => "Cancelled.", "已取消。", "已取消。";
    AiTimeout => "Timeout:", "超时：", "逾時：";
    AiSecondsUnit => "seconds (5–600)", "秒（5–600）", "秒（5–600）";
    AiTestConnection => "Test Connection", "测试连接", "測試連線";
    AiTesting => "Testing…", "正在测试…", "正在測試…";
    AiTestOk => "Connected.", "连接成功。", "連線成功。";
    AiTestModelMissing => "Connected, but the model wasn’t found in the list.", "已连接，但列表中未找到该模型。", "已連線，但列表中未找到該模型。";
    AiPrivacyLabel => "Privacy:", "隐私：", "隱私：";
    AiPrivacyNote => "By default only recognised text and annotation text are sent. The screenshot image is sent only if you turn it on above. Your API key stays in the macOS Keychain.", "默认只发送识别出的文字和标注文字；只有在上方开启后才会发送截图图片。API 密钥只保存在 macOS 钥匙串中。", "預設僅發送辨識出的文字和標注文字；僅有在上方開啟後才會發送截圖圖片。API 金鑰僅儲存在 macOS 鑰匙串中。";
    AiMenuTip => "AI Writing (⌘J)", "AI 写作（⌘J）", "AI 寫作（⌘J）";
    AiMenuDisabledTip => "Enable in Settings → AI Writing", "请在“设置 → AI”中启用 AI 写作", "請在“設定 → AI”中啟用 AI 寫作";
    AiOpenSettings => "Open AI Settings", "打开 AI 设置", "開啟 AI 設定";
    AiStop => "Stop", "停止", "停止";
    AiRetry => "Retry", "重试", "重試";
    AiInsert => "Insert as Text", "插入为文字", "插入為文字";
    AiReplace => "Replace Text", "替换文字", "替換文字";
    AiClose => "Close", "关闭", "關閉";
    AiReadingText => "Reading the screenshot’s text…", "正在识别截图中的文字…", "正在辨識截圖中的文字…";
    AiWriting => "Writing…", "正在生成…", "正在生成…";
    AiCopied => "Copied to the clipboard", "已拷贝到剪贴板", "已複製到剪貼板";
    AiStopped => "Stopped.", "已停止。", "已停止。";
    ToolSmartRedact => "Smart Redact (⌘⇧R)", "智能打码（⌘⇧R）", "智能打碼（⌘⇧R）";
    ToolSmartRedactBusy => "Finding sensitive info…", "正在查找敏感信息…", "正在查找敏感資訊…";
    ToastRedacted => "Redacted {0} items", "已打码 {0} 处", "已打碼 {0} 處";
    ToastRedactedOne => "Redacted 1 item", "已打码 1 处", "已打碼 1 處";
    ToastRedactUndo => "Press ⌘Z to undo", "按 ⌘Z 撤销", "按 ⌘Z 復原";
    ToastRedactNothing => "No new sensitive areas detected", "未检测到新的敏感区域", "未偵測到新的敏感區域";
    ToastRedactNothingDetail => "Use the Pixelate / Blur tool to hide anything by hand.", "可用马赛克 / 模糊工具手动遮盖。", "可用馬賽克 / 模糊工具手動遮蓋。";
    ToastRedactFailed => "Smart redaction failed", "智能打码失败", "智能打碼失敗";
    RedactAiFailed => "AI check failed. Review the image manually.", "AI 检查失败，请手动检查图片。", "AI 檢查失敗，請手動檢查圖片。";
    RedactAiLimited => "AI checked only part of the text. Review the rest manually.", "AI 只检查了部分文字，请手动检查其余内容。", "AI 只檢查了部分文字，請手動檢查其餘內容。";
    RedactOcrFailed => "Text check failed. Check the text manually.", "文字识别失败，请手动检查文字。", "文字辨識失敗，請手動檢查文字。";
    RedactFacesFailed => "Face detection failed. Check faces manually.", "人脸检测失败，请手动检查人脸。", "人臉偵測失敗，請手動檢查人臉。";
    RedactChecksFailed => "Several checks failed. Review the image manually.", "多项检测失败，请手动检查图片。", "多項偵測失敗，請手動檢查圖片。";
    RedactEnableChecks => "Enable a local check in Settings and try again.", "请在设置中启用至少一项本地检测后重试。", "請在設定中啟用至少一項本機偵測後再試。";
    RedactConfirmOne => "Redact 1 area?", "要为 1 处区域打码吗？", "要為 1 處區域打碼嗎？";
    RedactConfirmMany => "Redact {0} areas?", "要为 {0} 处区域打码吗？", "要為 {0} 處區域打碼嗎？";
    RedactConfirmDetail => "Apply {0} to the detected areas. Check the image before sharing. Press ⌘Z to undo all these changes at once.", "将使用“{0}”遮盖检测到的区域。分享前请检查图片，按 ⌘Z 可一次撤销本次打码。", "將使用「{0}」遮蓋偵測到的區域。分享前請檢查圖片，按 ⌘Z 可一次復原本次打碼。";
    RedactApply => "Apply Redactions", "应用打码", "套用打碼";
    RedactImageChanged => "Image changed during detection", "检测期间图片已更改", "偵測期間圖片已變更";
    RedactRunAgain => "Run Smart Redact again to check the latest edits.", "请重新运行智能打码，检查最新内容。", "請重新執行智能打碼，檢查最新內容。";
    AutoRedactStopped => "Screenshot not copied or saved", "截图未拷贝或保存", "截圖未複製或儲存";
    RedactRenderFailed => "Couldn’t render redactions. Try capturing again.", "无法生成打码图片，请重新截图。", "無法產生打碼圖片，請重新截圖。";
    RedactCheckBeforeSharing => "The screenshot is unchanged. Check it before sharing.", "截图未打码，分享前请检查。", "截圖未打碼，分享前請檢查。";
    ToastAutoRedacted => "Auto-redacted {0} items", "已自动打码 {0} 处", "已自動打碼 {0} 處";
    ToastAutoRedactedOne => "Auto-redacted 1 item", "已自动打码 1 处", "已自動打碼 1 處";
    RedactSectionLabel => "Smart redaction:", "智能打码：", "智能打碼：";
    RedactEmail => "Email addresses", "邮箱地址", "電子郵件地址";
    RedactPhone => "Phone numbers", "电话号码", "電話號碼";
    RedactIdCard => "ID card numbers", "身份证号", "身分證號碼";
    RedactBankCard => "Bank card numbers", "银行卡号", "銀行卡號";
    RedactSecret => "API keys & tokens", "API 密钥与令牌", "API 金鑰與權杖";
    RedactIp => "IP addresses", "IP 地址", "IP 地址";
    RedactUrlToken => "Tokens in links", "链接中的令牌", "鏈接中的權杖";
    RedactFaces => "Faces", "人脸", "人臉";
    RedactStyleLabel => "Redaction style:", "打码样式：", "打碼樣式：";
    RedactAiCheck => "Also check with AI (sends text only)", "同时用 AI 检查（仅发送文字）", "同時用 AI 檢查（僅發送文字）";
    RedactAuto => "Redact new screenshots automatically", "复制 / 保存新截图前自动打码", "複製 / 儲存新截圖前自動打碼";
    RedactNote => "Detects on this Mac; AI check needs AI Writing on.", "检测在本机完成；AI 检查需先启用 AI 写作。", "檢測在本機完成；AI 檢查需先啟用 AI 寫作。";

    // -- capture history (v0.6) ---------------------------------------------------
    CaptureHistory => "Capture History", "截图历史", "截圖歷史";
    HistoryFilterAll => "All", "全部", "全部";
    HistoryFilterScreenshots => "Screenshots", "截图", "截圖";
    HistoryFilterRecordings => "Recordings", "录屏", "錄影";
    HistoryFilterDocuments => "Editable", "可编辑", "可編輯";
    HistoryAlbums => "Smart Albums", "智能相册", "智慧相簿";
    HistoryAlbumsEmpty => "Smart Albums (0)", "智能相册（0）", "智慧相簿（0）";
    HistoryAlbumsEmptyHelp => "Choose New Smart Album to collect matching captures automatically, even if there are no matches yet.", "选择「新建智能相册」自动归集符合规则的项目。暂时没有匹配项也可以创建。", "選擇「新增智慧相簿」自動收集符合規則的項目。目前沒有符合項目也能建立。";
    HistoryAlbumsHelp => "Choose an album to open, edit or delete it. Counts cover every page of the current section before other filters.", "选择相册后可浏览、编辑或删除。计数涵盖当前分区所有页面，不受其他筛选条件影响。", "選擇相簿後可瀏覽、編輯或刪除。計數涵蓋目前分區所有頁面，不受其他篩選條件影響。";
    HistoryAlbumRow => "{0}. {1} ({2})", "{0}. {1}（{2}）", "{0}. {1}（{2}）";
    HistoryAlbumLeave => "Leave Smart Album", "退出智能相册", "離開智慧相簿";
    HistoryAlbumNew => "New Smart Album…", "新建智能相册…", "新增智慧相簿…";
    HistoryAlbumEdit => "Edit Smart Album…", "编辑智能相册…", "編輯智慧相簿…";
    HistoryAlbumDelete => "Delete Smart Album…", "删除智能相册…", "刪除智慧相簿…";
    HistoryAlbumConfirm => "Delete “{0}” and its rules? All captures will stay in your library.", "删除「{0}」和相册规则？所有项目都会保留在历史库中。", "刪除「{0}」和相簿規則？所有項目都會保留在歷史庫中。";
    HistoryAlbumReload => "Reload Smart Albums", "重新加载智能相册", "重新載入智慧相簿";
    HistoryAlbumRuleHelp => "All filled conditions must match. OCR supports AND and OR. Tags are exact. Dates include both days in UTC. Use YYYY-MM-DD or leave either date blank.", "所有已填条件须同时满足。OCR 支持 AND 和 OR，标签精确匹配。日期按 UTC 计算，含首尾两天。格式为 YYYY-MM-DD，任一日期可留空。", "所有已填條件須同時符合。OCR 支援 AND 和 OR，標籤精確比對。日期以 UTC 計算，含首尾兩天。格式為 YYYY-MM-DD，任一日期可留空。";
    HistoryAlbumName => "Album name", "相册名称", "相簿名稱";
    HistoryAlbumKeywords => "OCR keywords", "OCR 关键词", "OCR 關鍵字";
    HistoryAlbumTag => "Exact tag", "精确标签", "精確標籤";
    HistoryAlbumFrom => "From (UTC)", "起始日期（UTC）", "起始日期（UTC）";
    HistoryAlbumThrough => "Through (UTC)", "截止日期（UTC）", "截止日期（UTC）";
    HistoryAlbumPreview => "Matches in this section: {0}", "当前分区匹配数：{0}", "目前分區符合數：{0}";
    HistoryAlbumNoMatches => "No matches in this smart album", "此智能相册暂无匹配项", "此智慧相簿尚無符合項目";
    HistoryAlbumNoMatchesHelp => "Edit the album rules or wait for matching captures. New matches appear automatically.", "可以编辑相册规则，也可以等待符合条件的新项目自动加入。", "可以編輯相簿規則，也可以等待符合條件的新項目自動加入。";
    HistoryAlbumInvalidName => "Enter a name of 1–64 characters.", "请输入 1 至 64 个字符的名称。", "請輸入 1 至 64 個字元的名稱。";
    HistoryAlbumDuplicate => "This album name is already in use. Choose another.", "已有同名相册，请换个名称。", "已有同名相簿，請換個名稱。";
    HistoryAlbumNoRules => "Enter OCR keywords, a tag or a date.", "请填写 OCR 关键词、标签或日期。", "請填寫 OCR 關鍵字、標籤或日期。";
    HistoryAlbumInvalidField => "Use one line per field, up to 256 characters.", "每个字段限一行，最多 256 个字符。", "每個欄位限一行，最多 256 個字元。";
    HistoryAlbumInvalidDate => "Enter a valid date from 1970 onward as YYYY-MM-DD.", "请输入 1970 年起的有效日期，格式为 YYYY-MM-DD。", "請輸入 1970 年起的有效日期，格式為 YYYY-MM-DD。";
    HistoryAlbumReversed => "The start date must be on or before the end date.", "起始日期不能晚于截止日期。", "起始日期不能晚於截止日期。";
    HistoryAlbumFull => "You can keep up to 64 smart albums. Delete one to add another.", "最多可保存 64 个智能相册，请先删除一个。", "最多可儲存 64 個智慧相簿，請先刪除一個。";
    HistoryAlbumConflict => "Smart albums changed or are busy. Reload Smart Albums before trying again.", "智能相册已更改或正忙。请重新加载智能相册后再试。", "智慧相簿已變更或忙碌中。請重新載入智慧相簿後再試。";
    HistoryAlbumUnavailable => "Albums unavailable", "相册不可用", "相簿無法使用";
    HistoryAlbumLoadFailed => "Couldn’t read smart-albums.json. Check the file and reload smart albums. Your rules were left untouched.", "无法读取 smart-albums.json。请检查文件并重新加载智能相册。原规则未修改。", "無法讀取 smart-albums.json。請檢查檔案並重新載入智慧相簿。原規則未修改。";
    HistoryAlbumSaveFailed => "Couldn’t save smart albums. Check write access and available space, then try again.", "无法保存智能相册。请检查写入权限和剩余空间后重试。", "無法儲存智慧相簿。請檢查寫入權限和可用空間後再試。";
    HistorySavedFilters => "Saved Filters", "常用筛选", "常用篩選";
    HistorySavedFiltersEmpty => "Saved Filters (0)", "常用筛选（0）", "常用篩選（0）";
    HistorySavedFiltersEmptyHelp => "No saved filters yet. Choose Save Current Filters to name this search, tag and date range.", "暂无常用筛选。选择「保存当前筛选」，为当前搜索词、标签和日期范围命名。", "尚無常用篩選。選擇「儲存目前篩選」，為目前的搜尋詞、標籤和日期範圍命名。";
    HistorySavedFiltersHelp => "Choose a saved filter to apply it. Relative dates are recalculated each time.", "选择常用筛选即可应用，每次应用时重新计算相对日期。", "選擇常用篩選即可套用，每次套用時重新計算相對日期。";
    HistoryUpdateFilter => "Update Saved Filter…", "更新常用筛选…", "更新常用篩選…";
    HistoryChooseUpdateFilter => "Which saved filter should use the current search and filters?", "要用当前搜索和筛选条件更新哪个常用筛选？", "要以目前的搜尋和篩選條件更新哪個常用篩選？";
    HistoryUpdateFilterDetail => "Replace the saved conditions, including the search, tag and date range. The name and menu position stay the same.", "替换已保存的搜索词、标签、日期范围等条件。名称和菜单位置保持不变。", "取代已儲存的搜尋詞、標籤、日期範圍等條件。名稱和選單位置保持不變。";
    HistoryConfirmUpdateFilter => "Update Filter", "更新筛选", "更新篩選";
    HistorySaveFilter => "Save Current Filters…", "保存当前筛选…", "儲存目前篩選…";
    HistoryRenameFilter => "Rename Saved Filter…", "重命名常用筛选…", "重新命名常用篩選…";
    HistoryDeleteFilter => "Delete Saved Filter…", "删除常用筛选…", "刪除常用篩選…";
    HistoryChooseRenameFilter => "Which filter do you want to rename?", "要重命名哪个筛选组合？", "要重新命名哪個篩選組合？";
    HistoryChooseDeleteFilter => "Which filter do you want to delete?", "要删除哪个筛选组合？", "要刪除哪個篩選組合？";
    HistoryFilterName => "Filter name", "筛选组合名称", "篩選組合名稱";
    HistoryFilterNameEmpty => "Enter a filter name.", "请输入筛选组合名称。", "請輸入篩選組合名稱。";
    HistoryFilterNameDuplicate => "A filter with this name already exists. Choose another name.", "已有同名筛选组合，请换个名称。", "已有同名篩選組合，請換個名稱。";
    HistoryFiltersUpdated => "Saved filters updated", "已更新常用筛选", "已更新常用篩選";
    HistoryFiltersSaveFailed => "Couldn’t update saved filters", "无法更新常用筛选", "無法更新常用篩選";
    HistorySortLabel => "Sort by", "排序方式", "排序方式";
    HistorySortNewest => "Newest first", "最新优先", "最新優先";
    HistorySortOldest => "Oldest first", "最早优先", "最早優先";
    HistorySortFileName => "File name A–Z", "文件名 A–Z", "檔名 A–Z";
    HistorySortHelp => "Sort all results across pages without changing counts or checked items. Checked OCR lists and exports follow this order.", "对所有匹配项跨页排序，计数和勾选项保持不变。勾选的 OCR 清单和导出内容按显示顺序排列。", "為所有符合條件的項目跨頁排序，計數和勾選項目保持不變。勾選的 OCR 清單和匯出內容依顯示順序排列。";
    HistoryTimeRangeLabel => "Capture time", "截图时间", "截圖時間";
    HistoryStatusLabel => "Quick filter", "快速筛选", "快速篩選";
    HistoryStatusAll => "All ({0})", "全部（{0}）", "全部（{0}）";
    HistoryStatusWithOcr => "With OCR text ({0})", "有 OCR 文字（{0}）", "有 OCR 文字（{0}）";
    HistoryStatusWithoutOcr => "Without OCR text ({0})", "无 OCR 文字（{0}）", "無 OCR 文字（{0}）";
    HistoryStatusHelp => "Counts include every page after the other filters. Both OCR groups exclude recordings. Choose All to clear only this filter.", "各档计数涵盖符合其他条件的所有页面。两种 OCR 状态都排除录屏。选择「全部」仅清除此项。", "各選項的計數涵蓋符合其他條件的所有頁面。兩種 OCR 狀態都排除錄影。選擇「全部」僅清除此項。";
    HistoryOcrLengthLabel => "OCR length", "OCR 文字长度", "OCR 文字長度";
    HistoryOcrLengthNoText => "No text ({0})", "无文字（{0}）", "無文字（{0}）";
    HistoryOcrLengthShort => "Short text ({0})", "短文本（{0}）", "短文本（{0}）";
    HistoryOcrLengthLong => "Long text ({0})", "长文本（{0}）", "長文本（{0}）";
    HistoryOcrLengthHelp => "After trimming, short text has 1–{0} characters and long text has more. No text includes recordings. Search scope stays the same. Counts cover all pages matching the other filters.", "去除首尾空白后，1–{0} 个字符为短文本，更多为长文本。无文字包括录屏。切换长度不改变搜索范围。计数涵盖所有页面中符合其他条件的项目。", "去除首尾空白後，1–{0} 個字元為短文本，更多為長文本。無文字包括錄影。切換長度不會改變搜尋範圍。計數涵蓋所有頁面中符合其他條件的項目。";
    HistoryOcrLengthConflict => "This length conflicts with another filter. Set OCR length to All.", "文字长度与其他条件冲突。请将 OCR 文字长度改为「全部」。", "文字長度與其他條件衝突。請將 OCR 文字長度改為「全部」。";
    HistoryTagStatusLabel => "Tag status", "标签状态", "標籤狀態";
    HistoryTagStatusTagged => "Tagged ({0})", "已打标签（{0}）", "已加標籤（{0}）";
    HistoryTagStatusUntagged => "Untagged ({0})", "未打标签（{0}）", "未加標籤（{0}）";
    HistoryTagStatusHelp => "Counts include every page that matches the other filters, including any selected tag. All clears only Tag status.", "计数涵盖所有页面中符合其他条件的项目，包括所选标签。选择「全部」仅清除标签状态。", "計數涵蓋所有頁面中符合其他條件的項目，包括所選標籤。選擇「全部」僅清除標籤狀態。";
    HistoryTagStatusNamedConflict => "Untagged captures cannot match a specific tag. Choose All Tags or set Tag status to All.", "未打标签的项目无法匹配具体标签。请选择「全部标签」，或将标签状态改为「全部」。", "未加標籤的項目無法符合特定標籤。請選擇「全部標籤」，或將標籤狀態改為「全部」。";
    HistoryTagStatusCheckboxConflict => "To see tagged captures, uncheck Untagged. To keep the checkbox, set Tag status to All.", "要查看已打标签的项目，请取消勾选「无标签」。要保留勾选，请将标签状态改为「全部」。", "若要查看已加標籤的項目，請取消勾選「無標籤」。若要保留勾選，請將標籤狀態改為「全部」。";
    HistoryStatusConflictHelp => "The text filters conflict. Choose All under Quick filter or uncheck the text filter above.", "两项文字条件互相冲突。请将快速筛选改为「全部」，或取消勾选上方的文字条件。", "兩項文字條件互相衝突。請將快速篩選改為「全部」，或取消勾選上方的文字條件。";
    HistoryTimeRangeAll => "All time", "全部时间", "全部時間";
    HistoryTimeRangeToday => "Today", "今天", "今天";
    HistoryTimeRangeThisWeek => "This week", "本周", "本週";
    HistoryTimeRangeThisMonth => "This month", "本月", "本月";
    HistoryTimeRangeHelp => "Quick ranges end now. Weeks start on Monday and months on the 1st. Calendar selects a full local day. All time keeps other filters.", "快捷范围截至当前时间。本周从周一开始，本月从 1 日开始。日历可选本地时间的完整一天。全部时间保留其他筛选条件。", "快捷範圍截至目前時間。本週從週一開始，本月從 1 日開始。日曆可選本機時間的完整一天。全部時間保留其他篩選條件。";
    HistoryCalendar => "Calendar…", "日历…", "日曆…";
    HistoryCalendarTitle => "Capture calendar", "截图日历", "截圖日曆";
    HistoryCalendarHelp => "Each day counts matches across all pages. Stronger color means more matches. Choose a local date to replace the time range and keep the other filters.", "每日数字是所有页面的匹配总数，颜色越深表示数量越多。选择本地日期会替换时间范围，保留其他筛选条件。", "每日數字是所有頁面的符合項目總數，顏色越深表示數量越多。選擇本機日期會取代時間範圍，保留其他篩選條件。";
    HistoryCalendarWeekdays => "Mon Tue Wed Thu Fri Sat Sun", "一 二 三 四 五 六 日", "一 二 三 四 五 六 日";
    HistoryCalendarPrevious => "Previous month", "上个月", "上個月";
    HistoryCalendarNext => "Next month", "下个月", "下個月";
    HistoryCalendarCurrent => "Current month", "返回本月", "回到本月";
    HistoryCalendarCount => "{0} · Matches {1}", "{0} · 匹配 {1} 项", "{0} · 符合 {1} 項";
    HistoryCalendarSelected => "{0} · Selected", "{0} · 已选", "{0} · 已選";
    HistoryCalendarSkipped => "{0} is unavailable in this time zone.", "当前时区无法选择 {0}。", "目前時區無法選擇 {0}。";
    HistoryCalendarEmptyMonth => "No matches this month. Try another month or change filters.", "本月没有匹配项。请切换月份或调整筛选条件。", "本月沒有符合項目。請切換月份或調整篩選條件。";
    HistoryCalendarEmptyDay => "No matches on this date", "当天没有匹配项", "當天沒有符合項目";
    HistoryCalendarEmptyHelp => "Choose another date in Calendar or select All time to keep the other filters.", "请在日历中另选日期，或选“全部时间”保留其他筛选条件。", "請在日曆中另選日期，或選「全部時間」保留其他篩選條件。";
    HistoryCalendarChanged => "Counts or filters changed. Review the calendar and choose again.", "数量或筛选条件已变化，请核对日历后重新选择。", "數量或篩選條件已變更，請核對日曆後重新選擇。";
    HistoryCalendarUnavailable => "Couldn’t read local dates. Check the system clock and time zone, then try again.", "无法读取本地日期，请检查系统时间和时区后重试。", "無法讀取本機日期，請檢查系統時間和時區後重試。";
    HistoryClearFilters => "Clear Filters", "清除筛选", "清除篩選";
    HistoryClearFiltersHelp => "Clear the search and all filters to show all captures.", "清除搜索和所有筛选条件，显示全部截图。", "清除搜尋和所有篩選條件，顯示全部截圖。";
    HistoryTimeRange7Days => "Last 7 days", "近 7 天", "近 7 天";
    HistoryTimeRange30Days => "Last 30 days", "近 30 天", "近 30 天";
    HistoryShowAllCaptures => "Show all captures", "显示全部截图", "顯示全部截圖";
    HistoryRecordingTextHelp => "The selected text filter excludes recordings. Change the capture type or turn off that filter.", "当前文字条件排除录屏。请切换项目类型或关闭该条件。", "目前的文字條件排除錄影。請切換項目類型或關閉該條件。";
    HistoryNoFilterMatchesDetail => "Change a filter or show all captures.", "更改筛选条件，或显示全部截图。", "更改篩選條件，或顯示全部截圖。";
    HistorySearchPlaceholder => "Search with AND or OR", "搜索，支持 AND / OR", "搜尋，支援 AND / OR";
    HistoryAddFavorite => "Add to Favorites", "收藏", "加入最愛";
    HistoryRemoveFavorite => "Remove from Favorites", "取消收藏", "從最愛移除";
    HistoryFavoritesOnly => "Favorites only", "只看收藏", "只看最愛";
    HistoryFavoritesHelp => "Show only starred captures that match the current type and search.", "只显示符合当前类型和搜索条件的收藏项目。", "只顯示符合目前類型和搜尋條件的最愛項目。";
    HistoryFavoriteFailed => "Couldn’t save the change to Favorites", "无法保存收藏状态", "無法儲存最愛狀態";
    HistoryAllTags => "All Tags", "全部标签", "全部標籤";
    HistoryUntagged => "Untagged", "无标签", "無標籤";
    HistoryUntaggedHelp => "Show captures with no tags. This clears the selected tag. Choosing a tag turns this off. The count includes matches on all pages after other filters are applied.", "只显示没有任何标签的项目。勾选后清除已选标签，选择具体标签则退出无标签筛选。计数涵盖所有页面中同时满足其他筛选条件的项目。", "只顯示沒有任何標籤的項目。勾選後清除已選標籤，選取特定標籤則退出無標籤篩選。計數涵蓋所有頁面中同時符合其他篩選條件的項目。";
    HistoryTagFilter => "Filter by tag, or rename, merge or delete tags across the library", "按标签筛选，或在全库中重命名、合并或删除标签", "依標籤篩選，或在整個資料庫中重新命名、合併或刪除標籤";
    HistoryTagName => "Type or choose a tag", "输入或选择标签", "輸入或選擇標籤";
    HistoryTagHelp => "Check items on any page, then type or choose the tag to add, remove or replace. Tag names are case-sensitive.", "跨页勾选项目后，输入或选择要添加、移除或替换的标签。标签名区分大小写。", "跨頁勾選項目後，輸入或選擇要加入、移除或取代的標籤。標籤名稱區分大小寫。";
    HistoryAddTag => "Add Tag", "添加标签", "加入標籤";
    HistoryRemoveTag => "Remove Tag", "移除标签", "移除標籤";
    HistoryReplaceTag => "Replace Tag…", "替换标签…", "取代標籤…";
    HistoryReplaceTagTitle => "Replace “{0}” on checked items?", "要替换勾选项中的“{0}”吗？", "要取代勾選項目中的「{0}」嗎？";
    HistoryReplaceTagHelp => "Only checked items with this tag will change. If an item already has the new tag, only the old tag will be removed.", "只更改含此标签的勾选项。若已有新标签，则仅移除原标签。", "只變更含有此標籤的勾選項目。若已有新標籤，則只移除原標籤。";
    HistoryConfirmReplaceTag => "Replace", "替换", "取代";
    HistoryTagEditEmpty => "Enter or choose the tag to remove or replace.", "请输入或选择要移除或替换的标签。", "請輸入或選擇要移除或取代的標籤。";
    HistoryTagEditNone => "Check at least one item before removing or replacing a tag.", "请先勾选至少一项再移除或替换标签。", "請先勾選至少一個項目再移除或取代標籤。";
    HistoryTagEditNoMatches => "No items match the current filters. No tags were changed.", "当前筛选无匹配项，未更改标签。", "目前沒有符合篩選條件的項目，未變更標籤。";
    HistoryTagEmpty => "Enter a tag before adding it.", "添加标签前请输入标签。", "加入標籤前請輸入標籤。";
    HistoryTagNone => "Check at least one item before adding a tag.", "请先勾选至少一项再添加标签。", "請先勾選至少一個項目再加入標籤。";
    HistoryTagNoMatches => "No items match the current filters. No tag was added.", "当前筛选无匹配项，未添加标签。", "目前沒有符合篩選條件的項目，未加入標籤。";
    HistoryTagUnchanged => "All checked items already have this tag.", "勾选项均已有该标签。", "勾選的項目均已有此標籤。";
    HistoryTagNotPresent => "None of the checked items have this tag.", "勾选项均没有该标签。", "勾選的項目均沒有此標籤。";
    HistoryTagAdded => "Tag added", "已添加标签", "已加入標籤";
    HistoryTagRemoved => "Tag removed", "已移除标签", "已移除標籤";
    HistoryTagReplaced => "Tag replaced", "已替换标签", "已取代標籤";
    HistoryTagChangedCount => "Items changed: {0}", "实际更改了 {0} 项", "實際變更了 {0} 項";
    HistoryRenameTag => "Rename or Merge Tag…", "重命名或合并标签…", "重新命名或合併標籤…";
    HistoryRenameTagTitle => "Rename a tag across the library", "在全库中重命名标签", "在整個資料庫中重新命名標籤";
    HistoryRenameTagHelp => "Choose a tag, then type a new name or pick an existing tag to merge. This includes captures outside the current filter. Saved filters keep the original tag name.", "先选择标签，再输入新名称或选择已有标签进行合并。更改也适用于筛选范围外的项目。常用筛选仍保留原标签名。", "先選擇標籤，再輸入新名稱或選擇現有標籤進行合併。變更也適用於篩選範圍外的項目。常用篩選仍保留原標籤名稱。";
    HistoryTagSource => "Tag to rename", "要重命名的标签", "要重新命名的標籤";
    HistoryTagDestination => "New name or existing tag", "新名称或已有标签", "新名稱或現有標籤";
    HistoryTagInvalid => "Enter a different, nonempty name without control characters.", "请输入不同的新名称，不能为空或包含控制字符。", "請輸入不同的新名稱，不能空白或包含控制字元。";
    HistoryMergeTagTitle => "Merge these tags across the library?", "要在全库中合并这两个标签吗？", "要在整個資料庫中合併這兩個標籤嗎？";
    HistoryMergeTagHelp => "Captures with both tags will keep only the destination tag. This merge cannot be undone.", "同时带有这两个标签的项目将只保留目标标签。合并后无法撤销。", "同時具有這兩個標籤的項目將只保留目標標籤。合併後無法復原。";
    HistoryMergeTag => "Merge", "合并", "合併";
    HistoryTagRenamed => "Tag renamed across the library", "已在全库中重命名标签", "已在整個資料庫中重新命名標籤";
    HistoryTagMerged => "Tags merged across the library", "已在全库中合并标签", "已在整個資料庫中合併標籤";
    HistoryRenameTagFailed => "Couldn’t rename the tag. Check the current tags and try again.", "无法重命名标签，请核对当前标签后重试。", "無法重新命名標籤，請核對目前標籤後再試一次。";
    HistoryDeleteTag => "Delete Tag Everywhere…", "在全库中删除标签…", "在整個資料庫中刪除標籤…";
    HistoryChooseDeleteTag => "Choose a tag to delete everywhere", "选择要在全库中删除的标签", "選擇要在整個資料庫中刪除的標籤";
    HistoryDeleteTagTitle => "Delete the tag “{0}” everywhere?", "要在全库中删除标签“{0}”吗？", "要在整個資料庫中刪除標籤「{0}」嗎？";
    HistoryDeleteTagHelp => "This removes the tag from every capture, including later pages and captures hidden by filters. Captures, other tags, favorites, OCR text and saved filters stay intact. This cannot be undone.", "将从所有项目中移除该标签，包括后续页面和筛选范围外的项目。项目本身、其他标签、收藏、OCR 文字和常用筛选保持不变。此操作无法撤销。", "將從所有項目中移除這個標籤，包括後續頁面和篩選範圍外的項目。項目本身、其他標籤、最愛、OCR 文字和常用篩選保持不變。此操作無法復原。";
    HistoryConfirmDeleteTag => "Delete Tag", "删除标签", "刪除標籤";
    HistoryTagDeleted => "Tag deleted from all captures", "已从所有项目中删除标签", "已從所有項目中刪除標籤";
    HistoryDeleteTagFailed => "Couldn’t delete the tag. Check the current tags and try again.", "无法删除标签，请核对当前标签后重试。", "無法刪除標籤，請核對目前標籤後再試一次。";
    HistoryTagFailed => "Couldn’t save the tag change", "无法保存标签更改", "無法儲存標籤變更";
    HistoryTextOnly => "Text only", "只搜文字", "僅搜尋文字";
    HistoryNoText => "No text", "无文字", "無文字";
    HistoryTextPlaceholder => "Search OCR with AND or OR", "搜索 OCR，支持 AND / OR", "搜尋 OCR，支援 AND / OR";
    HistoryNoTextPlaceholder => "Names, titles, notes, tags", "文件名、标题、备注、标签", "檔名、標題、備註、標籤";
    HistoryTextOnlyHelp => "Apply the AND/OR query only to recognized text. Leave it blank for all images with text. Clears No text.", "仅在识别文字中应用 AND/OR 组合。留空可查看所有有文字的图片。勾选后取消「无文字」。", "僅在辨識文字中套用 AND/OR 組合。留空可檢視所有有文字的圖片。勾選後取消「無文字」。";
    HistoryNoTextHelp => "Show screenshots and documents with missing or blank indexed OCR text. Turns off Text only. Search matches file names, titles, notes and tags. Counts include all filtered pages.", "只显示索引中没有 OCR 文字的截图和文档。勾选后关闭「只搜文字」，搜索匹配文件名、标题、备注和标签。计数涵盖筛选后的所有页面。", "只顯示索引中沒有 OCR 文字的截圖和文件。勾選後關閉「僅搜尋文字」，搜尋比對檔名、標題、備註和標籤。計數涵蓋篩選後的所有頁面。";
    HistoryFilterLabel => "Filter captures by type", "按类型筛选历史项目", "依類型篩選歷史項目";
    HistoryMatchContext => "Search match · {0}", "命中片段 · {0}", "符合片段 · {0}";
    HistorySearchEmptyHelp => "Try fewer words, separate alternatives with OR or clear a filter.", "请减少关键词，用 OR 分隔备选词，或清除筛选。", "請減少關鍵字，用 OR 分隔替代詞，或清除篩選。";
    HistoryHitTitle => "OCR search matches", "OCR 搜索命中", "OCR 搜尋結果";
    HistoryHitCount => "Match {0}/{1}", "命中 {0}/{1}", "符合項目 {0}/{1}";
    HistoryHitPrevious => "Previous Match", "上一条", "上一筆";
    HistoryHitNext => "Next Match", "下一条", "下一筆";
    HistoryHitHelp => "The highlighted area estimates the match position. Use Previous Match and Next Match to move through the screenshot.", "高亮区域为命中词的估计位置。使用上一条和下一条在截图中跳转。", "醒目標示區域為符合詞語的估計位置。使用上一筆和下一筆在截圖中跳轉。";
    HistorySearchHelp => "Search OCR, names, titles, notes and tags. Spaces and AND require all words. OR separates alternatives, e.g. font AND missing OR error. Cards highlight matching text. Open a screenshot to locate OCR matches. Command-Shift-F focuses the first result.", "搜索 OCR、文件名、标题、备注和标签。空格或 AND 表示同时匹配，OR 分隔备选组合，如「字体 AND 缺少 OR 错误」。卡片高亮命中内容。打开截图可定位 OCR 命中词。按 Command-Shift-F 聚焦首个结果。", "搜尋 OCR、檔名、標題、備註和標籤。空格或 AND 表示同時符合，OR 分隔替代組合，例如「字型 AND 缺少 OR 錯誤」。卡片醒目標示符合內容。開啟截圖可定位 OCR 符合詞語。按 Command-Shift-F 聚焦第一個結果。";
    HistoryKeyboardHelp => "Use the arrow keys to browse, Space to select and Return to open. Command-F searches.", "方向键浏览，空格键选择，回车键打开，Command-F 搜索。", "方向鍵瀏覽，空白鍵選取，Return 鍵開啟，Command-F 搜尋。";
    HistoryItemAction => "{0}, {1}", "{0}，{1}", "{0}，{1}";
    HistoryItemSelected => "{0}, {1}, selected", "{0}，{1}，已选择", "{0}，{1}，已選取";
    HistoryCountOne => "{0} item", "共 {0} 项", "共 {0} 項";
    HistoryCount => "{0} items", "共 {0} 项", "共 {0} 項";
    HistorySelectedCount => "{0} selected", "已选择 {0} 项", "已選擇 {0} 項";
    HistorySelectAll => "Select All", "全选", "全選";
    HistoryAnnotateWith => "Annotate with…", "使用预设标注…", "使用預設標註…";
    HistoryAnnotateHelp => "Open one capture with a preset or preview a template for all checked screenshots and documents.", "用预设打开单项，或为全部勾选的截图和文档预览并套用模板。", "以預設開啟單一項目，或為所有勾選的截圖和文件預覽並套用範本。";
    HistoryAnnotateOne => "Check one or more screenshots or documents to use a template.", "请先勾选要套用模板的截图或文档。", "請先勾選要套用範本的截圖或文件。";
    HistoryBatchTemplates => "Apply Template to Checked Items…", "批量套用标注模板…", "批次套用標註範本…";
    HistoryBatchUndo => "Undo Last Template Batch…", "撤销上次批量套用…", "復原上次批次套用…";
    HistoryBatchUndoNone => "No template batch to undo in this session.", "本次运行暂无可撤销的模板批次。", "本次執行尚無可復原的範本批次。";
    HistoryBatchUndoConfirm => "Restore All Styles", "恢复全部样式", "還原全部樣式";
    HistoryBatchUndoHelp => "Restore the previous styles for every item changed in the last batch. If any item conflicts, all styles stay as they are.", "恢复上次批量更改的每一项原有的样式。若有任何冲突，所有样式均保持现状。", "還原上次批次變更的每個項目原有的樣式。若有任何衝突，所有樣式均維持現狀。";
    HistoryBatchUndoBlocked => "Undo paused by another item’s conflict", "其他项目有冲突，整批未撤销", "其他項目有衝突，整批未復原";
    HistoryBatchRestored => "Restored", "已恢复", "已還原";
    HistoryBatchUndoSummary => "Restored · {0}   Not restored · {1}", "已恢复 {0} 项 · 未恢复 {1} 项", "已還原 {0} 項 · 未還原 {1} 項";
    HistoryBatchReview => "Preview Each Item…", "逐张预览…", "逐張預覽…";
    HistoryBatchRange => "Template preview · {0}–{1} of {2}", "模板预览 · 第 {0}–{1} 项，共 {2} 项", "範本預覽 · 第 {0}–{1} 項，共 {2} 項";
    HistoryBatchReviewHelp => "Check the next-mark style for each capture. Skipped items keep their current style. Applying the batch leaves images and existing marks intact.", "请核对每张截图的下一笔样式。跳过的项目保留原样式，套用后原图与已有标注保持不变。", "請核對每張截圖的下一筆樣式。略過的項目保留原樣式，套用後原圖與現有標註維持不變。";
    HistoryBatchBefore => "Current · {0}", "当前 · {0}", "目前 · {0}";
    HistoryBatchAfter => "New · {0}", "更改后 · {0}", "變更後 · {0}";
    HistoryBatchNoStyle => "No assigned template", "未套用模板", "未套用範本";
    HistoryBatchDecode => "Couldn’t preview this image", "无法预览此图片", "無法預覽此圖片";
    HistoryPersonalStyle => "Personal template", "个人模板", "個人範本";
    HistoryBatchClear => "Remove the assigned template", "移除已套用的模板", "移除已套用的範本";
    HistoryBatchApply => "Apply to Checked Items", "套用到勾选项", "套用至勾選項目";
    HistoryBatchPreview => "Checked · {0}\nScreenshots and documents · {1}\nUnsupported recordings · {2}\nAlready assigned · {3}\n\nThis replaces the assigned style for the next mark when you reopen each item from History. Existing marks, files and your default template stay unchanged.", "共勾选 {0} 项\n可套用的截图和文档 {1} 项\n不支持的录屏 {2} 项\n其中已有模板 {3} 项\n\n会替换各项已套用的样式，从历史重新打开时用于下一笔。已有标注、文件和默认模板保持不变。", "共勾選 {0} 項\n可套用的截圖和文件 {1} 項\n不支援的錄影 {2} 項\n其中已有範本 {3} 項\n\n會取代各項目已套用的樣式，從歷史重新開啟時用於下一筆。現有標註、檔案和預設範本保持不變。";
    HistoryBatchSummary => "Updated · {0}   Unchanged · {1}   Failed · {2}", "成功更新 {0} 项 · 未更改 {1} 项 · 失败 {2} 项", "成功更新 {0} 項 · 未變更 {1} 項 · 失敗 {2} 項";
    HistoryBatchApplied => "Updated", "更新成功", "更新成功";
    HistoryBatchUnchanged => "Already matches", "无需更改", "無需變更";
    HistoryBatchChanged => "Item changed or no longer unique", "项目已变更或路径重复", "項目已變更或路徑重複";
    HistoryBatchMissing => "File missing or replaced", "文件缺失或已被替换", "檔案遺失或已被取代";
    HistoryBatchRecording => "Recording not supported", "录屏不支持标注", "錄影不支援標註";
    HistoryBatchSaveFailed => "Couldn’t save the template change", "无法保存模板更改", "無法儲存範本變更";
    HistoryBatchPending => "Wait for history edits to finish, then try again.", "请等待历史更改保存完成后重试。", "請等待歷史變更儲存完成後再試。";
    HistoryBatchLibraryFailed => "Couldn’t load personal templates. Built-in presets are available.", "无法加载个人模板，仍可使用内置预设。", "無法載入個人範本，仍可使用內建預設。";
    HistoryAnnotateRecording => "Recordings can’t be annotated. Check a screenshot or document.", "录屏不支持标注，请勾选截图或文档。", "錄影無法標註，請勾選截圖或文件。";
    HistoryAnnotateBusy => "Finish the current edit before applying a preset.", "请先完成当前编辑，再应用标注预设。", "請先完成目前的編輯，再套用標註預設。";
    HistoryOrganize => "Organize…", "批量整理…", "批次整理…";
    TagRulesMenu => "Auto-Tag Rules…", "自动标签规则…", "自動標籤規則…";
    TagRulesUndo => "Undo Last Auto-Tag Batch…", "撤销上次自动标签批次…", "復原上次自動標籤批次…";
    TagRulesHelp => "Local rules · {0} of {1}. Choose a rule to edit or add one. Preview runs all saved rules on every unarchived screenshot, regardless of filters or checks. Tags change only after confirmation.", "本地规则 {0}/{1}。选择规则即可编辑或新增。预览会对所有未归档截图运行全部已保存的规则，不受筛选或勾选影响。确认后才会更改标签。", "本機規則 {0}/{1}。選擇規則即可編輯或新增。預覽會對所有未封存截圖執行全部已儲存的規則，不受篩選或勾選影響。確認後才會變更標籤。";
    TagRulesEdit => "Add or Edit Rule…", "添加或编辑规则…", "新增或編輯規則…";
    TagRulesPreview => "Preview All Rules…", "预览全部规则…", "預覽全部規則…";
    TagRulesFields => "Choose at least one condition. All conditions must match. Text matches literal substrings, ignoring case. Use one line per field, up to {0} characters per condition and {1} for the required tag.", "至少设置一个条件，所有条件须同时满足。文字按字面包含匹配，忽略大小写。每个字段限一行，每个条件最多 {0} 个字符，必填标签最多 {1} 个字符。", "至少設定一個條件，所有條件須同時符合。文字按字面包含比對，忽略大小寫。每個欄位限一行，每個條件最多 {0} 個字元，必填標籤最多 {1} 個字元。";
    TagRulesOcr => "OCR text contains", "OCR 文字包含", "OCR 文字包含";
    TagRulesTitle => "Window title contains", "窗口标题包含", "視窗標題包含";
    TagRulesTagged => "Tagged", "已有标签", "已有標籤";
    TagRulesTarget => "Tag to add", "要添加的标签", "要加入的標籤";
    TagRulesInvalid => "Check the conditions and tag.", "请检查条件和标签。", "請檢查條件和標籤。";
    TagRulesDuplicate => "This rule already exists.", "该规则已存在。", "此規則已存在。";
    TagRulesLimit => "Rule limit reached. Edit or delete a rule first.", "规则数量已达上限，请先编辑或删除规则。", "規則數量已達上限，請先編輯或刪除規則。";
    TagRulesDelete => "Delete this rule? Existing tags will stay in place.", "删除这条规则？已有标签会保留。", "刪除此規則？已有標籤會保留。";
    TagRulesFileError => "Couldn’t read or save local tag rules. Check the file and reopen the rules.", "无法读取或保存本地标签规则。请检查文件并重新打开规则。", "無法讀取或儲存本機標籤規則。請檢查檔案並重新開啟規則。";
    TagRulesEmpty => "No unarchived screenshots match these rules.", "没有符合规则的未归档截图。", "沒有符合規則的未封存截圖。";
    TagRulesRange => "Auto-tag preview · {0}–{1} of {2}", "自动标签预览 · 第 {0}–{1} 项，共 {2} 项", "自動標籤預覽 · 第 {0}–{1} 項，共 {2} 項";
    TagRulesProtection => "Uncheck any screenshot to skip it. Favorites are locked. All existing tags are treated as manual. Tagged screenshots start unchecked. Check one to add tags without replacing any.", "取消勾选即可跳过单张截图。收藏项锁定。所有已有标签均按手动标签保护，默认不勾选。逐张勾选后只会追加标签，原标签保留。", "取消勾選即可略過單張截圖。最愛項目已鎖定。所有已有標籤均視為手動標籤，預設不勾選。逐張勾選後只會加入標籤，原標籤保留。";
    TagRulesFavorite => "Favorite · always skipped", "已收藏 · 始终跳过", "最愛 · 一律略過";
    TagRulesProtected => "Existing tags · check to opt in", "已有标签 · 勾选才会追加", "已有標籤 · 勾選才會加入";
    TagRulesSame => "All matching tags already exist", "已具备全部匹配标签", "已有所有符合的標籤";
    TagRulesMissing => "Preview unavailable · skipped", "无法预览 · 已跳过", "無法預覽 · 已略過";
    TagRulesNew => "New tags · {0}", "新增标签 · {0}", "新增標籤 · {0}";
    TagRulesApply => "Apply Tags", "应用标签", "套用標籤";
    TagRulesConfirm => "Add tags to {0} screenshots? You can undo the entire batch in this session.", "为 {0} 张截图追加标签？本次运行中可撤销整批操作。", "為 {0} 張截圖加入標籤？本次執行期間可復原整批操作。";
    TagRulesUndoConfirm => "Remove the tags added to {0} screenshots in the last batch? Any conflict cancels the entire undo.", "移除上次给 {0} 张截图追加的标签？若有冲突，整批均不撤销。", "移除上次為 {0} 張截圖加入的標籤？若有衝突，整批均不復原。";
    TagRulesRemove => "Undo Batch", "撤销整批操作", "復原整批操作";
    TagRulesSkipped => "All matches skipped. No tags changed.", "已跳过全部命中项，标签未更改。", "已略過全部符合項目，標籤未變更。";
    TagRulesDone => "Tags added to the selected screenshots.", "已为所选截图追加标签。", "已為所選截圖加入標籤。";
    TagRulesUndone => "Last auto-tag batch undone.", "已撤销上次自动标签批次。", "已復原上次自動標籤批次。";
    TagRulesUndoNone => "No auto-tag batch to undo in this session.", "本次运行暂无可撤销的自动标签批次。", "本次執行尚無可復原的自動標籤批次。";
    TagRulesConflict => "A screenshot or its history changed. No tags changed in this operation.", "截图或历史记录已更改，本次操作未更改任何标签。", "截圖或歷史記錄已變更，本次操作未變更任何標籤。";
    TagRulesWrite => "Couldn’t save the batch. All tags are unchanged.", "无法保存批次，所有标签保持不变。", "無法儲存批次，所有標籤維持不變。";
    InboxMenu => "Screenshot Inbox…", "截图收件箱…", "截圖收件匣…";
    MetadataMenu => "Screenshot Metadata Inspector…", "截图元数据检查器…", "截圖中繼資料檢查器…";
    MetadataSelect => "Check one PNG screenshot to inspect its metadata.", "请勾选一张 PNG 截图查看元数据。", "請勾選一張 PNG 截圖檢視中繼資料。";
    MetadataTitle => "Screenshot Metadata", "截图元数据", "截圖中繼資料";
    MetadataImage => "{0}  ·  {1} × {2} pixels", "{0}  ·  {1} × {2} 像素", "{0}  ·  {1} × {2} 像素";
    MetadataApp => "Source app  ·  {0}", "来源应用  ·  {0}", "來源應用程式  ·  {0}";
    MetadataWindow => "Window  ·  {0}", "窗口  ·  {0}", "視窗  ·  {0}";
    MetadataTime => "Captured  ·  {0}", "截图时间  ·  {0}", "截圖時間  ·  {0}";
    MetadataUnknown => "Not recorded", "未记录", "未記錄";
    MetadataEmbedded => "Embedded in the PNG", "PNG 内嵌信息", "PNG 內嵌資訊";
    MetadataNone => "No embedded metadata", "无内嵌元数据", "無內嵌中繼資料";
    MetadataCounts => "Text blocks {0}  ·  EXIF {1}  ·  Color data blocks {2}  ·  Other {3}", "文本块 {0}  ·  EXIF {1}  ·  色彩数据块 {2}  ·  其他 {3}", "文字區塊 {0}  ·  EXIF {1}  ·  色彩資料區塊 {2}  ·  其他 {3}";
    MetadataResolution => "Resolution  ·  {0} × {1} pixels per meter", "分辨率  ·  每米 {0} × {1} 像素", "解析度  ·  每公尺 {0} × {1} 像素";
    MetadataRatio => "Pixel density ratio  ·  {0} ∶ {1}", "像素密度比  ·  {0} ∶ {1}", "像素密度比  ·  {0} ∶ {1}";
    MetadataPreview => "Export preview", "导出预览", "匯出預覽";
    MetadataStripPreview => "Stripped copy  ·  {0} bytes  ·  No embedded metadata", "剥离副本  ·  {0} 字节  ·  无内嵌元数据", "移除後的副本  ·  {0} 位元組  ·  無內嵌中繼資料";
    MetadataKeepPreview => "Exact copy  ·  {0} bytes  ·  Keeps all PNG data", "原样副本  ·  {0} 字节  ·  保留全部 PNG 数据", "原樣副本  ·  {0} 位元組  ·  保留所有 PNG 資料";
    MetadataHelp => "Both copies preserve pixels and transparency. Lumora adds no history fields. Visible text stays in the image.", "两种副本均保留像素和透明度，不添加历史记录字段。画面中的可见文字仍会保留。", "兩種副本均保留像素與透明度，不加入歷史記錄欄位。畫面中的可見文字仍會保留。";
    MetadataColor => "Removing color information may change how the image looks.", "移除色彩信息可能影响显示效果。", "移除色彩資訊可能影響顯示效果。";
    MetadataStrip => "Export Stripped Copy…", "导出剥离副本…", "匯出移除中繼資料的副本…";
    MetadataKeep => "Export Exact Copy…", "导出原样副本…", "匯出原樣副本…";
    MetadataStripName => "Screenshot Stripped.png", "截图（已剥离）.png", "截圖（已移除中繼資料）.png";
    MetadataKeepName => "Screenshot Copy.png", "截图副本.png", "截圖副本.png";
    MetadataDecode => "Choose a valid, non-animated PNG screenshot.", "请选择有效的静态 PNG 截图。", "請選取有效的靜態 PNG 截圖。";
    MetadataSize => "This screenshot is too large to inspect.", "这张截图过大，无法检查。", "這張截圖過大，無法檢查。";
    MetadataWrite => "Couldn’t save the PNG copy. Choose another location.", "无法保存 PNG 副本，请选择其他位置。", "無法儲存 PNG 副本，請選取其他位置。";
    MetadataSaved => "PNG copy saved", "已保存 PNG 副本", "已儲存 PNG 副本";
    AuditMenu => "Screenshot Library Audit…", "截图库智能巡检台…", "截圖庫智慧巡檢臺…";
    AuditUndo => "Undo Last Audit Action…", "撤销上次巡检操作…", "復原上次巡檢操作…";
    AuditTitle => "Library audit report", "截图库巡检报告", "截圖庫巡檢報告";
    AuditTotals => "{0} active screenshots  ·  {1} findings", "未归档截图 {0} 张  ·  发现 {1} 项问题", "未封存截圖 {0} 張  ·  發現 {1} 個問題";
    AuditBroken => "Broken references", "失效引用", "失效參照";
    AuditUntagged => "Untagged screenshots", "未标注（无标签）", "未標註（無標籤）";
    AuditDuplicate => "Exact duplicates", "完全重复的截图", "完全重複的截圖";
    AuditLarge => "Large files", "超大文件", "超大檔案";
    AuditGroups => "{0} groups  ·  {1} extra copies", "{0} 组  ·  多余副本 {1} 张", "{0} 組  ·  多餘副本 {1} 張";
    AuditVolume => "{0} files ≥ {1} MiB  ·  {2} total", "{0} 个文件 ≥ {1} MiB  ·  共 {2}", "{0} 個檔案 ≥ {1} MiB  ·  共 {2}";
    AuditPage => "Findings {0}–{1} of {2}", "问题 {0}–{1}，共 {2} 项", "問題 {0}–{1}，共 {2} 項";
    AuditHelp => "Check findings to queue them, then review each action. Duplicate archive requests for the same file run once.", "勾选问题加入队列，再逐项确认操作。同一文件的重复归档请求只执行一次。", "勾選問題加入佇列，再逐項確認操作。同一檔案的重複封存要求只執行一次。";
    AuditEmpty => "No issues found in active screenshots.", "未归档截图中未发现问题。", "未封存截圖中未發現問題。";
    AuditUnavailable => "Report only · Check the file or refresh History", "仅报告 · 请检查文件或刷新历史库", "僅報告 · 請檢查檔案或重新整理歷史庫";
    AuditProtected => "Report only · Favorite or retained copy", "仅报告 · 收藏项或保留副本", "僅報告 · 最愛項目或保留的副本";
    AuditKeep => "Keep  ·  {0}", "保留  ·  {0}", "保留  ·  {0}";
    AuditLink => "Document  ·  {0}", "关联文档  ·  {0}", "關聯文件  ·  {0}";
    AuditReview => "Review Queue…", "查看处理队列…", "檢視處理佇列…";
    AuditNone => "Check at least one actionable finding first.", "请先勾选至少一项可处理的问题。", "請先勾選至少一個可處理的問題。";
    AuditProgress => "Queue  ·  {0} remaining  ·  {1} applied  ·  {2} skipped", "处理队列  ·  剩余 {0}  ·  已执行 {1}  ·  已跳过 {2}", "處理佇列  ·  剩餘 {0}  ·  已執行 {1}  ·  已略過 {2}";
    AuditScope => "Only History changes. Files stay in place. Stop discards pending actions. You can undo completed actions from Organize.", "只修改历史索引，文件保留在原处。停止会丢弃待处理项，已执行的操作可从批量整理菜单撤销。", "只修改歷史索引，檔案保留在原處。停止會捨棄待處理項目，已執行的操作可從批次整理選單復原。";
    AuditStop => "Stop Queue", "停止队列", "停止佇列";
    AuditRun => "Apply This Action", "执行本项", "執行此項";
    AuditUndoConfirm => "Undo this audit action? The previous history entry will be restored.", "撤销这次巡检操作并恢复原历史记录？", "復原這次巡檢操作並還原原本的歷史記錄？";
    AuditRestore => "Undo Action", "撤销操作", "復原操作";
    AuditUndoNone => "No audit actions to undo in this session.", "本次运行暂无可撤销的巡检操作。", "本次執行尚無可復原的巡檢操作。";
    AuditUndone => "Audit action undone", "已撤销巡检操作", "已復原巡檢操作";
    AuditDone => "Audit queue finished", "巡检队列已处理完毕", "巡檢佇列已處理完畢";
    AuditStopped => "Audit queue stopped", "巡检队列已停止", "巡檢佇列已停止";
    AuditConflict => "History or a file changed. This action was not applied. Run the audit again.", "历史记录或文件已变更，本项未执行。请重新巡检。", "歷史記錄或檔案已變更，此項未執行。請重新巡檢。";
    AuditWrite => "Couldn’t save this audit action. History is unchanged.", "无法保存本次巡检操作，历史记录未变。", "無法儲存本次巡檢操作，歷史記錄未變。";
    InboxTitle => "Screenshot Inbox · {0} of {1}", "截图收件箱 · 第 {0} 张，共 {1} 张", "截圖收件匣 · 第 {0} 張，共 {1} 張";
    InboxProgress => "Sorted · {0}    Skipped · {1}    Remaining · {2}", "已分拣 · {0}    已跳过 · {1}    剩余 · {2}", "已分類 · {0}    已略過 · {1}    剩餘 · {2}";
    InboxHelp => "Press a letter to sort one screenshot at a time. Save after sorting at least one. Skipped screenshots stay in the inbox.", "按字母键逐张分拣截图。分拣至少一张后即可保存，跳过的截图会留在收件箱。", "按字母鍵逐張分類截圖。分類至少一張後即可儲存，略過的截圖會留在收件匣。";
    InboxEmpty => "Inbox empty. Only unarchived screenshots without a project, tag or favorite star appear here.", "收件箱为空。这里只显示未加入项目、无标签、未收藏且未归档的截图。", "收件匣是空的。這裡只顯示未加入專案、無標籤、未加入最愛且未封存的截圖。";
    InboxComplete => "Screenshot Inbox · Review complete", "截图收件箱 · 已全部查看", "截圖收件匣 · 已全部檢視";
    InboxUnavailable => "Preview unavailable. Skip this screenshot or refresh History and try again.", "无法预览。请跳过此截图，或刷新历史库后重试。", "無法預覽。請略過這張截圖，或重新整理歷史庫後再試。";
    InboxProject => "Add to Project…", "加入项目…", "加入專案…";
    InboxTag => "Add Tag…", "打标签…", "加標籤…";
    InboxFavorite => "Favorite", "收藏", "加入最愛";
    InboxArchive => "Archive", "归档", "封存";
    InboxSkip => "Skip", "跳过", "略過";
    InboxUndo => "Undo Last Step", "撤销上一步", "復原上一步";
    InboxProjectHelp => "Choose an active project or type a new name to create one when you save.", "选择未归档的项目，或输入新名称，保存时创建项目。", "選擇未封存的專案，或輸入新名稱，儲存時建立專案。";
    InboxTagHelp => "Choose or enter one tag. A tag cannot be blank or contain control characters.", "选择或输入一个标签。标签不能为空或包含控制字符。", "選擇或輸入一個標籤。標籤不能空白或包含控制字元。";
    InboxAdd => "Add and Continue", "添加并继续", "加入並繼續";
    InboxDiscardTitle => "Discard unsaved inbox changes?", "放弃未保存的分拣结果？", "捨棄未儲存的分類結果？";
    InboxDiscard => "Discard Changes", "放弃更改", "捨棄變更";
    InboxResume => "Continue Review", "继续分拣", "繼續分類";
    InboxSaved => "Screenshots sorted · {0}", "已分拣截图 · {0}", "已分類截圖 · {0}";
    InboxConflict => "History changed. Nothing was saved. Refresh History and reopen Screenshot Inbox.", "历史记录已更改，未保存本次分拣。请刷新历史库后重新打开截图收件箱。", "歷史記錄已變更，未儲存這次分類。請重新整理歷史庫後再開啟截圖收件匣。";
    InboxWriteFailed => "Couldn’t save the inbox changes. History is unchanged.", "无法保存分拣结果，历史记录保持不变。", "無法儲存分類結果，歷史記錄維持不變。";
    ProjectMenu => "Project Workspace…", "项目工作区…", "專案工作區…";
    ProjectTitle => "Project Workspace", "项目工作区", "專案工作區";
    ProjectHelp => "Check screenshots in History to add or remove them here. A screenshot can belong to several projects. Save applies all changes.", "在历史库勾选截图后，可在这里加入或移出项目。一张截图可属于多个项目。点击「保存」应用全部更改。", "在歷史庫勾選截圖後，可在這裡加入或移出專案。一張截圖可屬於多個專案。按「儲存」套用全部變更。";
    ProjectPicker => "Choose a project", "选择项目", "選擇專案";
    ProjectNone => "Create your first project", "创建第一个项目", "建立第一個專案";
    ProjectNew => "New Project…", "新建项目…", "新增專案…";
    ProjectRename => "Rename…", "重命名…", "重新命名…";
    ProjectName => "Project name", "项目名称", "專案名稱";
    ProjectUseName => "Use Name", "使用此名称", "使用此名稱";
    ProjectNameHint => "Use a unique name of 1–64 characters.", "请输入 1 至 64 个字符的唯一名称。", "請輸入 1 至 64 個字元的唯一名稱。";
    ProjectDuplicate => "A project already has this name. Choose another.", "已有同名项目，请换个名称。", "已有同名專案，請換個名稱。";
    ProjectPin => "Pin", "置顶", "置頂";
    ProjectUnpin => "Unpin", "取消置顶", "取消置頂";
    ProjectPinned => "Pinned · {0}", "置顶 · {0}", "置頂 · {0}";
    ProjectArchive => "Archive", "归档", "封存";
    ProjectRestore => "Unarchive", "取消归档", "取消封存";
    ProjectArchived => "Archived · {0}", "已归档 · {0}", "已封存 · {0}";
    ProjectReadOnly => "Unarchive this project to change its members.", "取消归档后可更改项目成员。", "取消封存後可變更專案成員。";
    ProjectAdd => "Add Checked Screenshots", "加入勾选的截图", "加入勾選的截圖";
    ProjectRemove => "Remove Checked Screenshots", "移出勾选的截图", "移出勾選的截圖";
    ProjectChecked => "Checked screenshots · {0}", "已勾选截图 · {0}", "已勾選截圖 · {0}";
    ProjectSummary => "Screenshots · {0}    Total size · {1}    Newest first", "截图 · {0}    总大小 · {1}    最新在前", "截圖 · {0}    總大小 · {1}    最新在前";
    ProjectEmpty => "No screenshots in this project yet.", "此项目还没有截图。", "此專案還沒有截圖。";
    ProjectDelete => "Delete Project…", "删除项目…", "刪除專案…";
    ProjectDeleteTitle => "Delete “{0}”?", "删除「{0}」？", "刪除「{0}」？";
    ProjectDeleteHelp => "All screenshots and their other project memberships will be kept.", "所有截图及其与其他项目的关联都会保留。", "所有截圖及其與其他專案的關聯都會保留。";
    ProjectConfirmDelete => "Delete Project", "删除项目", "刪除專案";
    ProjectSaved => "Projects saved", "项目已保存", "專案已儲存";
    ProjectConflict => "History changed. Refresh History and reopen Project Workspace.", "历史记录已更改，请刷新历史库并重新打开项目工作区。", "歷史記錄已變更，請重新整理歷史庫並重新開啟專案工作區。";
    ProjectWriteFailed => "Could not save project changes.", "无法保存项目更改。", "無法儲存專案變更。";
    TimelineMenu => "Window Timeline…", "窗口时间线…", "視窗時間軸…";
    TimelineTitle => "Window Timeline", "窗口时间线", "視窗時間軸";
    TimelineSelect => "Check one screenshot to view its window timeline.", "请只勾选一张截图以查看窗口时间线。", "請只勾選一張截圖以檢視視窗時間軸。";
    TimelineNoSource => "This screenshot has no saved window title or app. Choose a window capture.", "这张截图没有保存窗口标题或应用信息。请选择一张窗口截图。", "這張截圖未儲存視窗標題或應用程式資訊。請選擇一張視窗截圖。";
    TimelineChanged => "This capture changed or its path is ambiguous. Refresh History and try again.", "截图已更改或路径对应多个项目。请刷新历史库后重试。", "截圖已變更或路徑對應多個項目。請重新整理歷史庫後再試。";
    TimelineHelp => "Compare consecutive captures from oldest to newest in this section. Filters are ignored. The checked screenshot is marked with ★.", "按从早到晚的顺序比较当前分区的相邻截图，忽略筛选条件。★ 表示勾选的截图。", "依時間先後比較目前分區的相鄰截圖，忽略篩選條件。★ 表示勾選的截圖。";
    TimelineWindow => "Same Window", "同一窗口", "同一視窗";
    TimelineApp => "Same App", "同一应用", "同一應用程式";
    TimelineScope => "Group screenshots by", "截图分组方式", "截圖分組方式";
    TimelinePair => "Pair {0} of {1}", "第 {0} 对，共 {1} 对", "第 {0} 對，共 {1} 對";
    TimelinePairs => "Choose a pair of captures", "选择一对截图", "選擇一對截圖";
    TimelinePrevious => "Previous Pair", "上一对", "上一對";
    TimelineNext => "Next Pair", "下一对", "下一對";
    TimelineEarlier => "Earlier · {0}", "较早 · {0}", "較早 · {0}";
    TimelineLater => "Later · {0}", "较晚 · {0}", "較晚 · {0}";
    TimelineOpenEarlier => "Open Earlier", "打开较早截图", "開啟較早截圖";
    TimelineOpenLater => "Open Later", "打开较晚截图", "開啟較晚截圖";
    TimelineSummary => "OCR lines · −{0} removed   +{1} added", "OCR 行变化 · −{0} 行删除   +{1} 行新增", "OCR 行變化 · −{0} 行刪除   +{1} 行新增";
    TimelineSingle => "Only one screenshot in this group. There is no pair to compare.", "此组只有一张截图，暂无可比较的相邻截图。", "此組只有一張截圖，尚無可比較的相鄰截圖。";
    TimelineMissing => "No indexed OCR text for these captures.", "这些截图没有已索引的 OCR 文字。", "這些截圖沒有已索引的 OCR 文字。";
    TimelineMissingEarlier => "No OCR text for the earlier capture. Showing the later text only.", "较早截图没有 OCR 文字，仅显示较晚截图的文字。", "較早截圖沒有 OCR 文字，僅顯示較晚截圖的文字。";
    TimelineMissingLater => "No OCR text for the later capture. Showing the earlier text only.", "较晚截图没有 OCR 文字，仅显示较早截图的文字。", "較晚截圖沒有 OCR 文字，僅顯示較早截圖的文字。";
    TimelineUnchanged => "No changes in the indexed OCR lines.", "已索引的 OCR 文字行没有变化。", "已索引的 OCR 文字行沒有變化。";
    HistoryMask => "Batch Redact…", "批量敏感信息打码…", "批次敏感資訊打碼…";
    HistoryMaskSelect => "Check 1–{0} PNG screenshots in the main History list.", "请在历史主列表中勾选 1–{0} 张 PNG 截图。", "請在歷史主列表中勾選 1–{0} 張 PNG 截圖。";
    HistoryMaskRules => "Scan locally using the checked rules and optional fields. Card matching checks the issuer prefix, length and Luhn checksum. ID matching includes 15- and 18-character patterns without validating the checksum. Keywords ignore case. Regex is case-sensitive and supports character classes, \\d, \\s, \\w, . ^ $ | ? * + and counted repeats. Groups are unavailable.", "在本机按勾选规则和可选输入检测。银行卡号检查发卡前缀、长度和 Luhn 校验位。身份证号按 15 或 18 位样式匹配，不验证校验位。关键词忽略大小写。正则区分大小写，支持字符类、\\d、\\s、\\w、. ^ $ | ? * + 和次数量词，不支持括号分组。", "在本機依勾選規則和選填內容偵測。銀行卡號檢查發卡前綴、長度和 Luhn 檢查碼。身分證號碼依 15 或 18 位樣式比對，不驗證檢查碼。關鍵字忽略大小寫。正規表示式區分大小寫，支援字元類別、\\d、\\s、\\w、. ^ $ | ? * + 和次數量詞，不支援括號分組。";
    HistoryMaskKeyword => "Keywords", "关键词", "關鍵字";
    HistoryMaskKeywordInput => "Keywords separated by commas (optional)", "关键词，用逗号分隔（可选）", "關鍵字，以逗號分隔（選填）";
    HistoryMaskRegex => "Regular expression", "正则表达式", "正規表示式";
    HistoryMaskRegexInput => "Regular expression (optional) · e.g. REF-\\d+", "正则表达式（可选），例如 REF-\\d+", "正規表示式（選填），例如 REF-\\d+";
    HistoryMaskInvalid => "Choose at least one rule. Use up to 32 keywords (512 characters total) and a valid regex of at most 128 characters that cannot match empty text.", "请至少选择一条规则。关键词最多 32 个、共 512 字符。正则须有效，最多 128 个字符，且不能匹配空文本。", "請至少選擇一條規則。關鍵字最多 32 個、共 512 字元。正規表示式須有效，最多 128 個字元，且不能比對空文字。";
    HistoryMaskScan => "Preview Matches", "预览命中区域", "預覽命中區域";
    HistoryMaskPreview => "{0} of {1} screenshots with masks · {2} regions", "{1} 张截图中有 {0} 张含遮罩，共 {2} 处", "{1} 張截圖中有 {0} 張含遮罩，共 {2} 處";
    HistoryMaskReview => "Uncheck a region or image to skip it. Drag on a preview to add masks. Review changes before applying. Only checked images with black masks get copies. Originals stay in History unless archived. Restore via {0} → {1}.", "可逐区或整图取消勾选，在预览上拖框补充遮罩。修改后请再次核对。仅为勾选且有黑色遮罩的图片生成副本。原图默认留在历史列表，若选择归档，可通过「{0} → {1}」恢复。", "可逐區或整張取消勾選，在預覽上拖曳補上遮罩。修改後請再次核對。僅為勾選且有黑色遮罩的圖片產生副本。原圖預設留在歷史列表，若選擇封存，可透過「{0} → {1}」還原。";
    HistoryMaskArchive => "Archive originals after saving copies", "保存副本后归档原图", "儲存副本後封存原圖";
    HistoryMaskManual => "Manual masks · x,y,width,height (px from top left) · use semicolons", "手动遮罩 · 左上角起算，x,y,宽,高（像素）· 多处用分号分隔", "手動遮罩 · 左上角起算，x,y,寬,高（像素）· 多處用分號分隔";
    HistoryMaskAreaInvalid => "Check image {0}. Enter up to 64 rectangles as x,y,width,height separated by semicolons. Use whole pixels within the image and positive sizes. Preview still shows the last valid masks.", "请检查第 {0} 张图。最多输入 64 个矩形，格式为 x,y,宽,高，多处用分号分隔。请使用图内整数像素和正宽高。预览仍显示上次有效的遮罩。", "請檢查第 {0} 張圖。最多輸入 64 個矩形，格式為 x,y,寬,高，多處用分號分隔。請使用圖內整數像素和正寬高。預覽仍顯示上次有效的遮罩。";
    HistoryMaskRefresh => "Refresh Preview", "刷新预览", "重新整理預覽";
    HistoryMaskRegions => "Masks · {0}", "遮罩 {0} 处", "遮罩 {0} 處";
    HistoryMaskNone => "No active masks. OCR may miss text. Drag to cover any missed areas.", "当前没有遮罩。OCR 可能漏识别，可拖框补充。", "目前沒有遮罩。OCR 可能漏辨識，可拖曳補上遮罩。";
    HistoryMaskFolder => "Lumora Redacted", "Lumora 打码副本", "Lumora 打碼副本";
    HistoryMaskChoose => "Choose a parent folder for a new folder containing only the masked PNGs.", "请选择保存位置。新建的文件夹中仅包含打码后的 PNG。", "請選擇儲存位置。新建的資料夾中僅包含打碼後的 PNG。";
    HistoryMaskFailed => "Couldn’t scan every screenshot. No masks applied.", "无法完成所有截图的识别，未应用打码。", "無法完成所有截圖的辨識，未套用打碼。";
    HistoryMaskChanged => "The files or History changed. Refresh and preview again.", "文件或历史记录已变更，请刷新后重新预览。", "檔案或歷史記錄已變更，請重新整理後再次預覽。";
    HistoryMaskLarge => "This batch is too large. Try fewer or smaller screenshots.", "本批图片过大，请减少截图数量或尺寸。", "本批圖片過大，請減少截圖數量或尺寸。";
    HistoryMaskWrite => "Couldn’t save the redacted copies. Originals remain in History.", "无法保存打码副本，原图仍在历史列表。", "無法儲存打碼副本，原圖仍在歷史列表。";
    HistoryMaskRollback => "History wasn’t updated. Check the selected folder for remaining copies.", "历史库未更新，请检查所选目录中是否留有副本。", "歷史庫未更新，請檢查所選目錄中是否留有副本。";
    HistoryMaskDone => "Redacted copies added to History. Original files kept.", "打码副本已入库，原图文件已保留。", "打碼副本已加入歷史庫，原圖檔案已保留。";
    HistoryPalette => "Color Picker & Palettes…", "取色与配色板…", "取色與調色盤…";
    HistoryPaletteSelect => "Check one PNG screenshot to pick colors.", "请勾选一张 PNG 截图取色。", "請勾選一張 PNG 截圖取色。";
    HistoryPaletteChanged => "The screenshot is missing or changed. Refresh History and try again.", "截图缺失或已变更，请刷新历史库后重试。", "截圖遺失或已變更，請重新整理歷史庫後再試。";
    HistoryPaletteSize => "This screenshot is too large to sample.", "这张截图过大，无法取色。", "這張截圖過大，無法取色。";
    HistoryPaletteHelp => "Click or drag to pick a pixel at the center of the grid. Use the arrow keys to move one pixel. Transparent areas appear on white.", "点按或拖动截图，取放大网格中心的颜色。方向键每次移动一个像素。透明区域按白底显示。", "點按或拖移截圖，擷取放大格線中央的顏色。方向鍵每次移動一個像素。透明區域以白底顯示。";
    HistoryPalettePoint => "Pixel ({0}, {1})", "像素 ({0}, {1})", "像素 ({0}, {1})";
    HistoryPaletteGrid => "9 × 9 pixel magnifier", "9 × 9 像素放大镜", "9 × 9 像素放大鏡";
    HistoryPaletteCopyHex => "Copy HEX", "复制 HEX", "複製 HEX";
    HistoryPaletteCopyRgb => "Copy RGB", "复制 RGB", "複製 RGB";
    HistoryPaletteCopyHsl => "Copy HSL", "复制 HSL", "複製 HSL";
    HistoryPaletteCopied => "Copied {0}", "已复制 {0}", "已複製 {0}";
    HistoryPaletteText => "Use as text", "设为文字色", "設為文字色";
    HistoryPaletteBackground => "Use as background", "设为背景色", "設為背景色";
    HistoryPaletteCheck => "Check contrast", "检查对比度", "檢查對比度";
    HistoryPaletteExample => "Sample text", "示例文字", "範例文字";
    HistoryPaletteInvalid => "Enter two HEX colors such as #336699 and #FFF.", "请输入两个 HEX 色值，如 #336699 和 #FFF。", "請輸入兩個 HEX 色值，例如 #336699 和 #FFF。";
    HistoryPaletteRatio => "WCAG {0}∶1  ·  Normal text {1}  ·  Large text {2}", "WCAG {0}∶1  ·  普通文字 {1}  ·  大号文字 {2}", "WCAG {0}∶1  ·  一般文字 {1}  ·  大字 {2}";
    HistoryPaletteBelow => "Below AA", "未达到 AA", "未達 AA";
    HistoryPaletteList => "Saved palettes", "已存配色板", "已存調色盤";
    HistoryPaletteEmpty => "No palettes yet", "暂无配色板", "尚無調色盤";
    HistoryPaletteColors => "Saved colors", "已存颜色", "已存顏色";
    HistoryPaletteLoad => "Choose a saved color", "选择已存颜色", "選取已存顏色";
    HistoryPaletteNew => "New palette…", "新建配色板…", "新增調色盤…";
    HistoryPaletteRename => "Rename…", "重命名…", "重新命名…";
    HistoryPaletteDelete => "Delete palette…", "删除配色板…", "刪除調色盤…";
    HistoryPaletteConfirm => "Delete “{0}” and all its colors?", "删除“{0}”及其中所有颜色？", "刪除「{0}」及其中所有顏色？";
    HistoryPaletteDeleteNow => "Delete palette", "删除配色板", "刪除調色盤";
    HistoryPaletteName => "Palette name", "配色板名称", "調色盤名稱";
    HistoryPaletteNewHelp => "The new palette starts with {0}. Changes are saved on this Mac.", "将用 {0} 创建配色板。更改保存在本机。", "將以 {0} 建立調色盤。變更儲存在這台 Mac。";
    HistoryPaletteAdd => "Add color", "添加颜色", "加入顏色";
    HistoryPaletteReplace => "Replace selected", "替换选中色", "替換所選顏色";
    HistoryPaletteRemove => "Remove color", "移除颜色", "移除顏色";
    HistoryPaletteSaved => "Palette saved on this Mac", "配色板已保存在本机", "調色盤已儲存在這台 Mac";
    HistoryPaletteNameInvalid => "Use a single-line name of 1–{0} characters.", "请使用 1–{0} 个字符的单行名称。", "請使用 1–{0} 個字元的單行名稱。";
    HistoryPaletteDuplicateName => "A palette already uses this name.", "已存在同名配色板。", "已有同名調色盤。";
    HistoryPaletteDuplicateColor => "This color is already in the palette.", "配色板中已有该颜色。", "調色盤中已有此顏色。";
    HistoryPaletteLimit => "You can save up to {0} palettes.", "最多可保存 {0} 个配色板。", "最多可儲存 {0} 個調色盤。";
    HistoryPaletteColorLimit => "Each palette holds up to {0} colors.", "每个配色板最多可存 {0} 种颜色。", "每個調色盤最多可存 {0} 種顏色。";
    HistoryPaletteRead => "Palettes unavailable. You can still pick, compare and copy colors.", "配色板不可用，仍可取色、比较和复制色值。", "調色盤無法使用，仍可取色、比較及複製色值。";
    HistoryPaletteConflict => "Palettes changed on disk. Reopen the picker to reload them.", "配色板文件已变更，请重新打开取色面板加载。", "調色盤檔案已變更，請重新開啟取色面板載入。";
    HistoryPaletteWrite => "Couldn’t save palette changes. Your previous colors are intact.", "无法保存配色板更改，已保留原有颜色。", "無法儲存調色盤變更，已保留原有顏色。";
    HistoryWatermark => "Batch Watermark…", "批量水印…", "批次浮水印…";
    WatermarkSelect => "Check 1–{0} PNG screenshots in History.", "请在历史库勾选 1–{0} 张 PNG 截图。", "請在歷史庫勾選 1–{0} 張 PNG 截圖。";
    WatermarkHelp => "Use one line of text. Margins apply to the chosen edges. The next step previews one screenshot and lists every checked item.", "请输入单行文字，边距从所选边缘计算。下一步将预览一张截图，并列出全部勾选项。", "請輸入單行文字，邊距從所選邊緣計算。下一步將預覽一張截圖，並列出全部勾選項目。";
    WatermarkText => "Watermark text", "水印文字", "浮水印文字";
    WatermarkPosition => "Position", "位置", "位置";
    WatermarkOpacity => "Opacity (1–100%)", "不透明度 (1–100%)", "不透明度 (1–100%)";
    WatermarkFont => "Font size (6–256 px)", "字号 (6–256 像素)", "字級 (6–256 像素)";
    WatermarkMargin => "Margin (0–4096 px)", "边距 (0–4096 像素)", "邊距 (0–4096 像素)";
    WatermarkTL => "↖ Top left", "↖ 左上", "↖ 左上";
    WatermarkTC => "↑ Top center", "↑ 顶部居中", "↑ 上方置中";
    WatermarkTR => "↗ Top right", "↗ 右上", "↗ 右上";
    WatermarkML => "← Middle left", "← 左侧居中", "← 左側置中";
    WatermarkMC => "· Center", "· 正中", "· 正中";
    WatermarkMR => "→ Middle right", "→ 右侧居中", "→ 右側置中";
    WatermarkBL => "↙ Bottom left", "↙ 左下", "↙ 左下";
    WatermarkBC => "↓ Bottom center", "↓ 底部居中", "↓ 下方置中";
    WatermarkBR => "↘ Bottom right", "↘ 右下", "↘ 右下";
    WatermarkInvalidText => "Enter a single line of 1–{0} visible characters.", "请输入 1–{0} 个可见字符的单行文字。", "請輸入 1–{0} 個可見字元的單行文字。";
    WatermarkInvalid => "Check this field — {0}", "请检查「{0}」", "請檢查「{0}」";
    WatermarkRender => "Couldn’t render the watermark. Try shorter text or a smaller font.", "无法绘制水印，请缩短文字或减小字号。", "無法繪製浮水印，請縮短文字或縮小字級。";
    WatermarkPreview => "Preview and Review", "预览并核对清单", "預覽並核對清單";
    WatermarkNoMatches => "No screenshots are ready to preview. Check the reason for each file below. If the text doesn’t fit, reduce the font size or margin.", "没有可预览的截图。请查看下方各项原因。若文字超出图像范围，请减小字号或边距。", "沒有可預覽的截圖。請查看下方各項原因。若文字超出圖片範圍，請縮小字級或邊距。";
    WatermarkReview => "Ready · {0} of {1}. The preview shows the first ready screenshot. Ready items will be added to History as new PNGs. Originals stay unchanged.", "命中 {0}/{1} 项。预览显示首张命中截图，仅将命中项另存为新 PNG 并加入历史库。原图保持不变。", "符合 {0}/{1} 項。預覽顯示首張符合的截圖，僅將符合項目另存為新 PNG 並加入歷史庫。原圖保持不變。";
    WatermarkReady => "Ready · x {0}, y {1} px", "命中 · x {0}，y {1} 像素", "符合 · x {0}，y {1} 像素";
    WatermarkUnsupported => "Requires a PNG screenshot", "需要 PNG 截图", "需要 PNG 截圖";
    WatermarkFit => "Text or margin exceeds the image", "文字或边距超出图像范围", "文字或邊距超出圖片範圍";
    WatermarkChanged => "Missing or changed source or history entry", "源图或历史条目缺失或已变更", "來源圖片或歷史項目遺失或已變更";
    WatermarkDecode => "Couldn’t decode PNG", "无法解码 PNG", "無法解碼 PNG";
    WatermarkSize => "Image too large", "图像过大", "圖片過大";
    WatermarkWrite => "Couldn’t save copy or history entry", "无法保存副本或历史条目", "無法儲存副本或歷史項目";
    WatermarkFailed => "Failed · {0}", "失败 · {0}", "失敗 · {0}";
    WatermarkCreate => "Create Copies…", "生成副本…", "建立副本…";
    WatermarkChoose => "Choose a folder for the new watermarked PNGs", "选择保存新水印 PNG 的文件夹", "選擇儲存新浮水印 PNG 的資料夾";
    WatermarkBack => "Edit Watermark", "修改水印", "編輯浮水印";
    WatermarkSaved => "Added to History · {0}", "已入库 · {0}", "已加入歷史庫 · {0}";
    WatermarkReport => "Added to History · {0} of {1}", "已入库 {0}/{1} 项", "已加入歷史庫 {0}/{1} 項";
    HistoryCollage => "Compare Screenshots…", "多图拼版对比…", "多圖拼版對比…";
    HistoryCollageHelp => "Screenshots stay at their original size. Choose titles and check the preview for shortened text. The exported PNG is added to History.", "截图保留原尺寸。可逐格设置标题，请在预览中检查过长的标题是否被省略。导出的 PNG 会加入历史库。", "截圖保留原始尺寸。可逐格設定標題，請在預覽中檢查過長的標題是否被省略。匯出的 PNG 會加入歷史庫。";
    HistoryCollageLayout => "Layout", "布局", "版面配置";
    HistoryCollageGrid => "Grid", "网格", "格狀";
    HistoryCollageHorizontal => "Horizontal", "横排", "橫排";
    HistoryCollageVertical => "Vertical", "竖排", "直排";
    HistoryCollageTitle => "Cell title", "单格标题", "單格標題";
    HistoryCollageNone => "No title", "无标题", "無標題";
    HistoryCollageFile => "Filename", "文件名", "檔名";
    HistoryCollageCustom => "Custom", "自定义", "自訂";
    HistoryCollageInvalidTitle => "Cell {0} needs a single line of 1–{1} characters.", "请为第 {0} 格输入 1–{1} 个字符的单行标题。", "請為第 {0} 格輸入 1–{1} 個字元的單行標題。";
    HistoryCollagePreview => "Live preview · {0} × {1} px", "实时预览 · {0} × {1} px", "即時預覽 · {0} × {1} px";
    HistoryCollageRender => "Couldn’t draw the preview. Try smaller screenshots.", "无法绘制预览，请尝试较小的截图。", "無法繪製預覽，請嘗試較小的截圖。";
    HistoryCollageSources => "Check the marked sources and refresh History before exporting.", "请检查标记的源图，刷新历史库后再导出。", "請檢查標記的來源圖片，重新整理歷史庫後再匯出。";
    HistoryCollageMissing => "Missing", "源图缺失", "來源圖片遺失";
    HistoryCollageReplaced => "Replaced or modified", "源图已被替换或修改", "來源圖片已被替換或修改";
    HistoryCollageUnverified => "Couldn’t verify source", "无法核验源图", "無法驗證來源圖片";
    HistoryCollageName => "Screenshot Comparison.png", "截图对比.png", "截圖對比.png";
    HistoryCollageWrite => "Couldn’t save the comparison PNG and history entry.", "无法保存对比图和历史记录。", "無法儲存對比圖和歷史記錄。";
    HistoryCollageSaved => "Comparison PNG saved and added to History", "对比图已保存并加入历史库", "對比圖已儲存並加入歷史庫";
    HistoryLongImage => "Stitch Screenshots…", "多图拼接长图…", "多圖拼接長圖…";
    HistoryLongSelect => "Check 2–{0} PNG screenshots only.", "请只勾选 2–{0} 张 PNG 截图。", "請只勾選 2–{0} 張 PNG 截圖。";
    HistoryLongHelp => "Images stack from top to bottom, centered at original size. Choose a screenshot and a position, then click Move to change the order.", "按列表从上到下拼接，原尺寸居中。选择截图和目标位置后点“移动”即可调序。", "依清單由上往下拼接，原尺寸置中。選擇截圖和目標位置後按「移動」即可調整順序。";
    HistoryLongSource => "Screenshot", "截图", "截圖";
    HistoryLongPosition => "To position", "移至第几张", "移至第幾張";
    HistoryLongMove => "Move", "移动", "移動";
    HistoryLongGap => "Gap (px)", "间距 (px)", "間距 (px)";
    HistoryLongColor => "Background", "背景色", "背景色";
    HistoryLongInvalid => "Enter a gap of 0–{0} pixels and a color in #RRGGBB format.", "请输入 0–{0} 像素的间距和 #RRGGBB 格式的背景色。", "請輸入 0–{0} 像素的間距和 #RRGGBB 格式的背景色。";
    HistoryLongReview => "Review Overlaps", "检查重叠区域", "檢查重疊區域";
    HistoryLongTrimHelp => "Enter how many pixels to crop from the top of each screenshot. Suggestions use exact matching rows between adjacent images of equal width. Leave 0 to keep the full image. The new PNG will be added to History.", "填写每张截图顶部要裁掉的像素数。建议值来自相邻等宽图片完全相同的重叠行。保留 0 可留下完整截图。新 PNG 会加入历史库。", "填寫每張截圖頂端要裁掉的像素數。建議值來自相鄰等寬圖片完全相同的重疊列。保留 0 可留下完整截圖。新 PNG 會加入歷史庫。";
    HistoryLongSuggestion => "Suggested crop · {0} px", "建议裁剪 {0} px", "建議裁剪 {0} px";
    HistoryLongTrim => "Crop top (px)", "裁掉顶部 (px)", "裁掉頂端 (px)";
    HistoryLongCrop => "Use whole pixels from 0 up to one less than the screenshot height.", "请输入非负整数，裁剪像素数须小于该截图高度。", "請輸入非負整數，裁剪像素數須小於該截圖高度。";
    HistoryLongExport => "Export PNG…", "导出 PNG…", "匯出 PNG…";
    HistoryLongName => "Stitched Screenshots.png", "拼接长图.png", "拼接長圖.png";
    HistoryLongChanged => "A screenshot or the history index changed. Refresh History and try again.", "截图或历史索引已变更，请刷新历史库后重试。", "截圖或歷史索引已變更，請重新整理歷史庫後再試。";
    HistoryLongDecode => "Couldn’t read a selected PNG. Check the source files.", "无法读取勾选的 PNG，请检查源文件。", "無法讀取勾選的 PNG，請檢查來源檔案。";
    HistoryLongSize => "The images are too large. Select fewer or smaller screenshots, or reduce the gap.", "图片过大，请减少截图数量、尺寸或间距。", "圖片過大，請減少截圖數量、尺寸或間距。";
    HistoryLongDestination => "Choose a new PNG name without an existing file or matching Lumora document.", "请使用新的 PNG 文件名，避开已有文件和同名 Lumora 文档。", "請使用新的 PNG 檔名，避開現有檔案和同名 Lumora 文件。";
    HistoryLongWrite => "Couldn’t save the stitched PNG and history entry.", "无法保存拼接长图和历史记录。", "無法儲存拼接長圖和歷史記錄。";
    HistoryLongRollback => "History wasn’t updated. Check the export folder for a remaining PNG.", "历史库未更新，请检查导出目录中是否留有 PNG。", "歷史庫未更新，請檢查匯出目錄中是否留有 PNG。";
    HistoryLongSaved => "Stitched PNG saved and added to History", "拼接长图已保存并加入历史库", "拼接長圖已儲存並加入歷史庫";
    HistoryReview => "Review OCR Words…", "OCR 词语质检…", "OCR 詞語檢查…";
    HistoryReviewSelect => "Check one capture to review its OCR text.", "请只勾选一张截图进行 OCR 质检。", "請只勾選一張截圖進行 OCR 檢查。";
    HistoryReviewNoText => "This capture has no indexed OCR text to review.", "此截图没有可核对的 OCR 索引文字。", "此截圖沒有可核對的 OCR 索引文字。";
    HistoryReviewEmpty => "No words flagged for review.", "未发现需要核对的词。", "未發現需要核對的詞。";
    HistoryReviewProgress => "{0} · {1} of {2} reviewed", "{0} · 已核对 {1}/{2} 个词", "{0} · 已核對 {1}/{2} 個詞";
    HistoryReviewScore => "Low confidence in this text run ({0}%)", "此识别片段的置信度较低（{0}%）", "此辨識片段的信賴度較低（{0}%）";
    HistoryReviewRule => "Possible character recognition error", "可能存在字符识别错误", "可能有字元辨識錯誤";
    HistoryReviewHelp => "Edit the highlighted word and confirm to correct it. Ignore skips this occurrence. Accept Remaining keeps the current and all following words unchanged.", "修改高亮词后点确认即可修正。忽略仅跳过此处。接受剩余项会保留当前及后续词的原文。", "修改反白詞後按確認即可修正。忽略只會略過此處。接受剩餘項目會保留目前及後續詞的原文。";
    HistoryReviewWord => "Word to review", "待核对词", "待核對詞";
    HistoryReviewConfirm => "Confirm", "确认", "確認";
    HistoryReviewIgnore => "Ignore", "忽略", "忽略";
    HistoryReviewAccept => "Accept Remaining", "接受剩余项", "接受剩餘項目";
    HistoryReviewInvalid => "Enter a different, nonblank correction on one line, up to 256 characters.", "请输入不同于原文的非空修正，限一行，最多 256 个字符。", "請輸入與原文不同的非空修正，限一行，最多 256 個字元。";
    HistoryReviewSummary => "Reviewed {0} · Confirmed {1} · Corrected {2} · Ignored {3}", "已核对 {0} · 确认 {1} · 修正 {2} · 忽略 {3}", "已核對 {0} · 確認 {1} · 修正 {2} · 忽略 {3}";
    HistoryReviewSave => "Save corrections to the searchable OCR text? The original image stays unchanged.", "将修正保存到可搜索的 OCR 文字中吗？原图保持不变。", "要將修正儲存至可搜尋的 OCR 文字嗎？原圖保持不變。";
    HistoryTranslate => "Translate OCR Text…", "OCR 文字翻译对照…", "OCR 文字翻譯對照…";
    HistoryTranslateSelect => "Check one capture to translate its OCR text.", "请只勾选一张截图来翻译 OCR 文字。", "請只勾選一張截圖來翻譯 OCR 文字。";
    HistoryTranslateEmpty => "This capture has no indexed OCR text to translate.", "此截图没有可翻译的 OCR 索引文字。", "此截圖沒有可翻譯的 OCR 索引文字。";
    HistoryTranslateLarge => "The text is too long. Shorten the glossary entries or choose a smaller capture.", "文字过长，请缩短术语或选择较小的截图。", "文字過長，請縮短術語或選擇較小的截圖。";
    HistoryTranslateTitle => "OCR comparison · {0}", "OCR 翻译对照 · {0}", "OCR 翻譯對照 · {0}";
    HistoryTranslateOffline => "Offline · Local dictionary and rules only. Unknown words stay unchanged. Nothing is sent online.", "离线翻译 · 仅使用本机词典和规则。未收录的词保留原文，文字不会上传。", "離線翻譯 · 僅使用本機詞典和規則。未收錄的詞保留原文，文字不會上傳。";
    HistoryTranslateLimit => "The OCR index may contain only part of the capture. Copy All includes only the displayed translation across all pages.", "OCR 索引可能仅含部分文字。复制全文只包含所有对照页中的译文。", "OCR 索引可能僅含部分文字。複製全文只包含所有對照頁中的譯文。";
    HistoryTranslateChinese => "English → Chinese", "英文 → 中文", "英文 → 中文";
    HistoryTranslateEnglish => "Chinese → English", "中文 → 英文", "中文 → 英文";
    HistoryTranslateSwitch => "Switch Direction", "切换方向", "切換方向";
    HistoryTranslateOriginal => "Original", "原文", "原文";
    HistoryTranslateResult => "Translation", "译文", "譯文";
    HistoryTranslatePage => "Lines {0}–{1} of {2}", "第 {0}–{1} 行，共 {2} 行", "第 {0}–{1} 行，共 {2} 行";
    HistoryTranslatePrevious => "Previous", "上一页", "上一頁";
    HistoryTranslateNext => "Next", "下一页", "下一頁";
    HistoryTranslateCopy => "Copy", "复制", "複製";
    HistoryTranslateCopyRow => "Copy translation of line {0}", "复制第 {0} 行译文", "複製第 {0} 行譯文";
    HistoryTranslateAll => "Copy All Translations", "复制全部译文", "複製全部譯文";
    HistoryTranslateCopied => "Translation copied", "已复制译文", "已複製譯文";
    HistoryTranslateCopiedRow => "Copied line {0}", "已复制第 {0} 行", "已複製第 {0} 行";
    HistoryTranslateClose => "Close", "关闭", "關閉";
    HistoryTranslateGlossary => "Glossary…", "术语表…", "術語表…";
    HistoryTranslateEdit => "Bilingual glossary", "双语术语表", "雙語術語表";
    HistoryTranslateHelp => "One pair per line, e.g. Save = 存档. Enter English on the left and Chinese on the right. Pairs override the dictionary in both directions.", "每行一组，左边英文，右边中文，例如 Save = 存档。术语在两个翻译方向都优先于内置词典。", "每行一組，左邊英文，右邊中文，例如 Save = 存檔。術語在兩個翻譯方向都優先於內建詞典。";
    HistoryTranslateLocal => "Save on this Mac for future translations. Clear the list to use only the built-in dictionary.", "保存在本机，后续翻译自动使用。清空列表可恢复为仅使用内置词典。", "儲存在本機，後續翻譯自動使用。清空清單可恢復為僅使用內建詞典。";
    HistoryTranslateTemporary => "The local glossary is unavailable. Edits apply to this panel only.", "本机术语表不可用。更改仅在本次面板中生效。", "本機術語表無法使用。變更僅在本次面板中生效。";
    HistoryTranslateApply => "Apply", "应用", "套用";
    HistoryTranslateInvalid => "Check line {0}. Use one = and two nonblank terms of at most {1} characters each.", "请检查第 {0} 行。用一个 = 分隔两个非空术语，每个最多 {1} 个字符。", "請檢查第 {0} 行。用一個 = 分隔兩個非空術語，每個最多 {1} 個字元。";
    HistoryTranslateDuplicate => "Line {0} repeats an English or Chinese term. Use each term once.", "第 {0} 行的英文或中文术语重复。每个术语只能出现一次。", "第 {0} 行的英文或中文術語重複。每個術語只能出現一次。";
    HistoryTranslateFull => "Glossary too large. Use up to {0} pairs and reduce extra spaces.", "术语表过大。请限制在 {0} 组以内并减少多余空格。", "術語表過大。請限制在 {0} 組以內並減少多餘空格。";
    HistoryTranslateChanged => "The glossary changed or cannot be read. Reopen the panel to reload it.", "术语表已更改或无法读取。请重新打开面板以载入术语表。", "術語表已變更或無法讀取。請重新開啟面板以載入術語表。";
    HistoryTranslateSaveFailed => "Could not save the glossary. Your previous terms are unchanged.", "无法保存术语表，原术语保持不变。", "無法儲存術語表，原術語保持不變。";
    HistoryTable => "Extract OCR Table…", "提取 OCR 表格…", "擷取 OCR 表格…";
    HistoryTableSelect => "Check one capture to extract a table.", "请只勾选一张截图来提取表格。", "請只勾選一張截圖來擷取表格。";
    HistoryTableEmpty => "No table found. Look for at least two rows with aligned columns.", "未检测到表格。请选择至少有两行且列对齐的截图。", "未偵測到表格。請選擇至少有兩列且欄位對齊的截圖。";
    HistoryTableLarge => "This table exceeds 1,024 cells. Capture a smaller area.", "表格超过 1,024 个单元格，请截取较小区域。", "表格超過 1,024 個儲存格，請擷取較小的範圍。";
    HistoryTableTitle => "Review OCR table", "核对 OCR 表格", "核對 OCR 表格";
    HistoryTableSummary => "{0} · {1} rows × {2} columns\nMerged text starts in the leftmost cell. Missing cells stay blank. Edit any cell for this copy only. Markdown uses the first row as the header.", "{0} · {1} 行 × {2} 列\n跨列文字放在最左格，缺失的单元格留空。逐格修正仅影响本次复制。Markdown 将首行用作表头。", "{0} · {1} 列 × {2} 欄\n跨欄文字放在最左格，缺少的儲存格留空。逐格修正僅影響本次複製。Markdown 會將第一列用作標題列。";
    HistoryTableCell => "Row {0}, column {1}", "第 {0} 行，第 {1} 列", "第 {0} 列，第 {1} 欄";
    HistoryTableFormat => "Copy format", "复制格式", "複製格式";
    HistoryTableTsv => "TSV (spreadsheet)", "TSV（电子表格）", "TSV（試算表）";
    HistoryTableCsv => "CSV (comma-separated)", "CSV（逗号分隔）", "CSV（逗號分隔）";
    HistoryTableMarkdown => "Markdown table", "Markdown 表格", "Markdown 表格";
    HistoryTableCopy => "Copy Table", "复制表格", "複製表格";
    HistoryTableCopied => "OCR table copied", "已复制 OCR 表格", "已複製 OCR 表格";
    HistoryEntities => "Extract OCR Entities…", "提取 OCR 实体…", "擷取 OCR 實體…";
    WorkbenchMenu => "OCR Extraction Workbench…", "OCR 结构化提取工作台…", "OCR 結構化擷取工作臺…";
    WorkbenchTitle => "OCR results · {0}", "OCR 提取结果 · {0}", "OCR 擷取結果 · {0}";
    WorkbenchSelect => "Check one screenshot to extract its OCR text.", "请只勾选一张截图来提取 OCR 内容。", "請只勾選一張截圖來擷取 OCR 內容。";
    WorkbenchEmpty => "This screenshot has no indexed OCR text.", "这张截图没有已索引的 OCR 文字。", "這張截圖沒有已索引的 OCR 文字。";
    WorkbenchNoMatches => "No links, email addresses, dates, amounts, code blocks or table rows found.", "未找到链接、邮箱、日期、金额、代码块或表格行。", "找不到連結、電子郵件地址、日期、金額、程式碼區塊或表格列。";
    WorkbenchLarge => "The workbench can show up to 512 results from 20,000 characters of OCR text.", "工作台最多可从 20,000 个 OCR 字符中显示 512 条结果。", "工作臺最多可從 20,000 個 OCR 字元中顯示 512 筆結果。";
    WorkbenchHelp => "{0} results. Copy a single value or all values. Save to Note appends every group to this screenshot’s existing note.", "共 {0} 条结果。可逐项复制或全部复制。保存到备注会将所有分类追加到这张截图的现有备注中。", "共 {0} 筆結果。可逐項複製或全部複製。儲存至備註會將所有分類附加至這張截圖的現有備註。";
    WorkbenchCode => "Code block", "代码块", "程式碼區塊";
    WorkbenchTableRow => "Table row", "表格行", "表格列";
    WorkbenchCopyItem => "Copy result {0}", "复制第 {0} 条结果", "複製第 {0} 筆結果";
    WorkbenchCopyAll => "Copy All", "全部复制", "全部複製";
    WorkbenchSave => "Save to Note", "保存到备注", "儲存至備註";
    WorkbenchCopied => "Copied result {0}", "已复制第 {0} 条结果", "已複製第 {0} 筆結果";
    WorkbenchCopiedAll => "All OCR results copied", "已复制全部 OCR 提取结果", "已複製所有 OCR 擷取結果";
    WorkbenchSaved => "OCR results added to the screenshot note", "OCR 提取结果已追加到截图备注", "OCR 擷取結果已附加至截圖備註";
    HistoryEntitiesTitle => "Review OCR entities", "核对 OCR 实体", "核對 OCR 實體";
    HistoryEntitiesNone => "Check one or more captures first.", "请先勾选要提取的截图。", "請先勾選要擷取的截圖。";
    HistoryEntitiesNoMatches => "No links, email addresses, dates or amounts found in the checked OCR text.", "勾选项的 OCR 文字中未找到链接、邮箱、日期或金额。", "勾選項目的 OCR 文字中找不到連結、電子郵件地址、日期或金額。";
    HistoryEntitiesLarge => "Select fewer captures. A review can include up to 512 entities and 4 MiB of OCR text.", "请减少勾选项。一次最多核对 512 个实体和 4 MiB 的 OCR 文字。", "請減少勾選項目。一次最多核對 512 個實體和 4 MiB 的 OCR 文字。";
    HistoryEntitiesSummary => "Checked items · {0}    Entities · {1}\nUncheck false matches. Copy one value per line or append each value to its source note. Existing lines stay intact and are not repeated.", "已勾选 {0} 项，找到 {1} 个实体。\n请取消勾选误报。复制时每行一个值，追加时写入对应项目的备注，保留原文并跳过已有的行。", "已勾選 {0} 項，找到 {1} 個實體。\n請取消勾選誤判項目。複製時每行一個值，附加時寫入對應項目的備註，保留原文並略過已有的行。";
    HistoryEntitiesRow => "Item {0} · {1}", "第 {0} 项 · {1}", "第 {0} 項 · {1}";
    HistoryEntitiesLink => "Link", "链接", "連結";
    HistoryEntitiesEmail => "Email", "邮箱", "電子郵件";
    HistoryEntitiesDate => "Date", "日期", "日期";
    HistoryEntitiesAmount => "Amount", "金额", "金額";
    HistoryEntitiesCopy => "Copy Selected", "复制选中项", "複製所選項目";
    HistoryEntitiesNotes => "Append to Notes", "追加到备注", "附加至備註";
    HistoryEntitiesExcluded => "All entities were excluded. Nothing was copied or saved.", "已排除全部实体，未复制或写入。", "已排除全部實體，未複製或寫入。";
    HistoryEntitiesCopied => "Selected OCR entities copied", "已复制选中的 OCR 实体", "已複製所選的 OCR 實體";
    HistoryEntitiesSaved => "OCR entities added to notes", "OCR 实体已追加到备注", "OCR 實體已附加至備註";
    HistoryEntitiesUnchanged => "The selected values are already in their source notes.", "选中的值已在对应项目的备注中。", "所選的值已在對應項目的備註中。";
    HistoryEntitiesConflict => "A capture or the history index changed or is unavailable. Review the entities again.", "截图或历史索引已变化或不可用，请重新核对实体。", "截圖或歷史索引已變更或無法使用，請重新核對實體。";
    HistoryEntitiesFailed => "Couldn’t save the notes. Check write access and available space. No notes changed.", "备注保存失败，请检查写入权限和可用空间。所有备注均未更改。", "備註儲存失敗，請檢查寫入權限和可用空間。所有備註均未變更。";
    HistoryOcrReplace => "Find and Replace Checked OCR…", "批量查找替换勾选项 OCR…", "批次尋找與取代勾選項目 OCR…";
    HistoryOcrReplaceUndo => "Undo Last OCR Replacement", "撤销上次 OCR 替换", "復原上次 OCR 取代";
    HistoryOcrReplaceNone => "Check at least one item to search its indexed OCR text.", "请先勾选要查找 OCR 文字的项目。", "請先勾選要尋找 OCR 文字的項目。";
    HistoryOcrReplaceHelp => "Find literal, case-sensitive text in checked items on every page. Leave Replace blank to delete matches. Only indexed OCR text will change.", "按字面查找所有页面勾选项中的文字，区分大小写。替换留空可删除命中文字。仅修改索引中的 OCR 文字。", "依字面尋找所有頁面勾選項目的文字，區分大小寫。取代留空可刪除符合的文字。僅修改索引中的 OCR 文字。";
    HistoryOcrReplaceInvalid => "Enter text to find and a different replacement. Use one line per field, up to 256 characters.", "请输入查找文字，替换内容须与原文不同。每个字段限一行，最多 256 个字符。", "請輸入尋找文字，取代內容須與原文不同。每個欄位限一行，最多 256 個字元。";
    HistoryOcrReplaceLarge => "A result exceeds 20,000 characters or the preview exceeds 4 MiB. Shorten the replacement or check fewer items.", "单条结果超过 20,000 个字符或预览超过 4 MiB。请缩短替换内容或减少勾选项。", "單筆結果超過 20,000 個字元或預覽超過 4 MiB。請縮短取代內容或減少勾選項目。";
    HistoryOcrReplaceReview => "Preview OCR Changes", "预览 OCR 修改", "預覽 OCR 修改";
    HistoryOcrReplaceSummary => "Checked · {0}   Items to change · {1}   Matches · {2}\nOnly the history index will be updated. Original files stay unchanged.", "勾选 {0} 项 · 将修改 {1} 项 · 命中 {2} 处\n仅更新历史索引，原文件保持不变。", "勾選 {0} 項 · 將修改 {1} 項 · 符合 {2} 處\n僅更新歷史索引，原始檔案保持不變。";
    HistoryOcrReplaceUndoReview => "Restore the previous indexed OCR text for {0} items? Review each change before confirming.", "要恢复 {0} 项之前的 OCR 索引文字吗？请逐项核对后确认。", "要還原 {0} 項先前的 OCR 索引文字嗎？請逐項確認後再復原。";
    HistoryOcrReplaceRow => "{0}. {1} · Matches · {2}", "{0}. {1} · 命中 {2} 处", "{0}. {1} · 符合 {2} 處";
    HistoryOcrReplaceBefore => "Before", "修改前", "修改前";
    HistoryOcrReplaceAfter => "After", "修改后", "修改後";
    HistoryOcrReplaceBlank => "(empty text)", "（空文字）", "（空白文字）";
    HistoryOcrReplaceSkipped => "Skipped · No indexed OCR text", "已跳过 · 没有 OCR 索引文字", "已略過 · 沒有 OCR 索引文字";
    HistoryOcrReplaceUnchanged => "No match · Unchanged", "未命中 · 保持原文", "沒有符合項目 · 保留原文";
    HistoryOcrReplaceNoMatches => "No text to replace in the checked items.", "勾选项中没有可替换的文字。", "勾選項目中沒有可取代的文字。";
    HistoryOcrReplaceApply => "Apply OCR Changes", "确认修改 OCR", "確認修改 OCR";
    HistoryOcrReplaceDone => "OCR changes saved", "已保存 OCR 修改", "已儲存 OCR 修改";
    HistoryOcrReplaceUndone => "Previous OCR text restored", "已恢复原 OCR 文字", "已還原原始 OCR 文字";
    HistoryOcrReplaceUndoNone => "No OCR replacement to undo in this session.", "本次运行暂无可撤销的 OCR 替换。", "本次執行尚無可復原的 OCR 取代。";
    HistoryOcrReplaceBusy => "History is busy. Wait for the current update and try again.", "历史库正忙，请等待当前更新完成后重试。", "歷史庫忙碌中，請等待目前的更新完成後重試。";
    HistoryOcrReplaceConflict => "An item, source file or history index changed or is unavailable. Nothing was written. Review the batch again.", "项目、源文件或历史索引已变更或不可用。整批未写入，请重新核对。", "項目、來源檔案或歷史索引已變更或無法使用。整批未寫入，請重新核對。";
    HistoryOcrReplaceFailed => "Couldn’t save OCR changes. Nothing was written. Check write access and available space.", "无法保存 OCR 修改。整批未写入，请检查写入权限和剩余空间。", "無法儲存 OCR 修改。整批未寫入，請檢查寫入權限和可用空間。";
    HistoryRenameScreenshots => "Rename Checked Screenshots…", "批量重命名勾选截图…", "批次重新命名勾選截圖…";
    HistoryRenameUndo => "Undo Last Rename", "撤销上次重命名", "復原上次重新命名";
    HistoryRenameNone => "Check at least one screenshot to rename.", "请先勾选至少一张截图以重命名。", "請先勾選至少一張截圖以重新命名。";
    HistoryRenameNoScreenshots => "The checked items contain no screenshots. Recordings and documents keep their names.", "勾选项中没有截图，录屏和文档不会改名。", "勾選項目中沒有截圖，錄影和文件不會重新命名。";
    HistoryRenameTemplateTitle => "Rename screenshot template", "截图重命名模板", "截圖重新命名範本";
    HistoryRenameTemplateField => "Name template without extension", "名称模板（不含扩展名）", "名稱範本（不含副檔名）";
    HistoryRenameTemplateHelp => "Use {date}, {tag} and {seq}. The date is UTC, the tag joins all tags with a hyphen, and the sequence follows the current display order. Linked .lumora documents follow the new stem.", "可使用 {date}、{tag} 和 {seq}。日期采用 UTC，多个标签用连字符连接，序号按当前显示顺序生成。配套 .lumora 文档会跟随新的文件名。", "可使用 {date}、{tag} 和 {seq}。日期採用 UTC，多個標籤以連字號連接，序號依目前顯示順序產生。配套 .lumora 文件會跟隨新的檔名。";
    HistoryRenameReview => "Preview screenshot renames", "预览截图重命名", "預覽截圖重新命名";
    HistoryRenameExample => "Screenshot {date} {tag} {seq}", "截图 {date} {tag} {seq}", "截圖 {date} {tag} {seq}";
    HistoryRenameInvalid => "Enter a name. Supported fields are {date}, {tag} and {seq}.", "请输入名称。支持 {date}、{tag} 和 {seq} 字段。", "請輸入名稱。支援 {date}、{tag} 和 {seq} 欄位。";
    HistoryRenameApply => "Rename", "重命名", "重新命名";
    HistoryRenameDuplicate => "Several files would use this name", "多个文件将使用同一名称", "多個檔案將使用同一名稱";
    HistoryRenameOccupied => "Name already in use", "名称已被占用", "名稱已被使用";
    HistoryRenameTooLong => "File name too long", "文件名过长", "檔名過長";
    HistoryRenameSource => "Source unavailable, changed or shared", "源文件不可用、已变更或被多项共用", "來源檔案無法使用、已變更或由多個項目共用";
    HistoryRenameUndoReview => "Screenshots to restore · {0}\nLinked documents will also return to their previous names. Existing files will not be overwritten.", "将恢复 {0} 张截图及其关联文档的原名。不会覆盖现有文件。", "將還原 {0} 張截圖及其關聯文件的原名。不會覆寫現有檔案。";
    HistoryRenameRollback => "Some files could not be restored. Check the original and new names before trying again.", "部分文件未能恢复，请核对原名和新名称后再试。", "部分檔案無法還原，請核對原名和新名稱後再試。";
    HistoryRenamePreview => "Screenshots to rename · {0}\nSkipped non-screenshots or duplicates · {1}\nConflicts · {2}\n\nConfirming moves the files and linked documents together. The last confirmed rename can be undone from the Organize menu.", "将重命名的截图 {0} 张\n跳过的非截图或重复项 {1} 项\n冲突 {2} 项\n\n确认后会同时移动截图和配套文档。上次确认的重命名可从「批量整理」菜单撤销。", "將重新命名的截圖 {0} 張\n略過的非截圖或重複項目 {1} 項\n衝突 {2} 項\n\n確認後會同時移動截圖和配套文件。上次確認的重新命名可從「批次整理」選單復原。";
    HistoryRenameConflict => "Resolve the listed name conflicts before confirming.", "请先解决列出的名称冲突，再确认执行。", "請先解決列出的名稱衝突，再確認執行。";
    HistoryRenameNoChanges => "The template produces the current names. No files will move.", "模板生成的就是当前文件名，不会移动文件。", "範本產生的就是目前檔名，不會移動檔案。";
    HistoryRenameDone => "Screenshots renamed", "截图已重命名", "截圖已重新命名";
    HistoryRenameUndone => "Screenshot rename undone", "已撤销截图重命名", "已復原截圖重新命名";
    HistoryRenameUndoNone => "There is no confirmed screenshot rename to undo.", "没有可撤销的已确认截图重命名。", "沒有可復原的已確認截圖重新命名。";
    HistoryRenameBusy => "Wait for the current history update to finish, then try again.", "请等待当前历史更新完成后重试。", "請等待目前歷史更新完成後再試。";
    HistoryRenameChanged => "A screenshot or its name changed. Preview the rename again.", "截图或文件名已变更，请重新预览重命名。", "截圖或檔名已變更，請重新預覽重新命名。";
    HistoryRenameFailed => "Couldn’t rename the screenshots. Original files and history were restored when possible.", "无法重命名截图，已尽可能恢复原文件和历史库。", "無法重新命名截圖，已盡可能還原原始檔案和歷史庫。";
    HistoryArchiveRules => "Auto-Archive Rules…", "自动归档规则…", "自動封存規則…";
    HistoryArchiveView => "View Archive", "查看归档区", "檢視封存區";
    HistoryArchiveExit => "Back to History", "返回历史列表", "返回歷史列表";
    HistoryArchiveLabel => "Archive", "归档区", "封存區";
    HistoryArchiveRestore => "Restore Checked to History", "将勾选项恢复到历史列表", "將勾選項目還原到歷史列表";
    HistoryArchiveEmpty => "Archive is empty", "归档区为空", "封存區是空的";
    HistoryArchiveEmptyHelp => "Use the Archive menu to set rules or return to History.", "使用「归档区」菜单设置规则或返回历史列表。", "使用「封存區」選單設定規則或返回歷史列表。";
    HistoryArchiveActiveEmpty => "Your captures are in the archive.", "已有项目在归档区。", "已有項目在封存區。";
    HistoryArchiveActiveHelp => "Choose Organize → View Archive to browse or restore them.", "选择「批量整理 → 查看归档区」浏览或恢复。", "選擇「批次整理 → 檢視封存區」瀏覽或還原。";
    HistoryArchiveRulesHelp => "Check the main list when History opens. Either condition can match. Favorites are always protected. Confirm before archiving. Clear both fields to turn rules off.", "打开历史库时检查主列表，满足任一条件即可匹配。收藏项始终受保护。归档前需预览并确认。两项留空可关闭规则。", "開啟歷史庫時檢查主列表，符合任一條件即可。最愛項目一律受保護。封存前需預覽並確認。兩項留空可關閉規則。";
    HistoryArchiveDays => "Age in days (strictly older than)", "超过多少天后归档", "超過多少天後封存";
    HistoryArchiveTag => "Exact tag name", "标签名（完全匹配）", "標籤名稱（完全符合）";
    HistoryArchiveInvalidDays => "Enter a positive whole number of days or leave it blank.", "天数须为正整数，也可留空。", "天數須為正整數，也可留空。";
    HistoryArchiveInvalidTag => "Enter one tag without control characters.", "请输入一个不含控制字符的标签。", "請輸入一個不含控制字元的標籤。";
    HistoryArchiveNext => "Review Rules…", "预览规则…", "預覽規則…";
    HistoryArchiveReview => "Review auto-archive", "确认自动归档", "確認自動封存";
    HistoryArchivePreview => "To archive · {0}\nMatching favorites protected · {1}\n\nFiles stay on disk. Restore items from Organize → View Archive.", "将归档 {0} 项，已保护匹配的收藏项 {1} 项。\n\n原文件保留在磁盘上。可在「批量整理 → 查看归档区」中恢复。", "將封存 {0} 項，已保護符合的最愛項目 {1} 項。\n\n原始檔案保留在磁碟上。可在「批次整理 → 檢視封存區」中還原。";
    HistoryArchiveNone => "No eligible items. Matching favorites protected · {0}", "没有可归档的项目。已保护匹配的收藏项 {0} 项。", "沒有可封存的項目。已保護符合的最愛項目 {0} 項。";
    HistoryArchiveOff => "Both fields are blank. Save to turn off automatic reviews.", "两项均为空，保存后将关闭自动归档检查。", "兩項皆空白，儲存後將關閉自動封存檢查。";
    HistoryArchiveSaveOnly => "Save Rules Only", "仅保存规则", "僅儲存規則";
    HistoryArchiveApply => "Archive Items", "归档项目", "封存項目";
    HistoryArchiveSaveAndApply => "Save Rules and Archive", "保存规则并归档", "儲存規則並封存";
    HistoryArchiveSaved => "Archive rules saved", "归档规则已保存", "封存規則已儲存";
    HistoryArchiveDone => "Moved to Archive", "已移入归档区", "已移入封存區";
    HistoryArchiveRestored => "Restored to History", "已恢复至历史列表", "已還原至歷史列表";
    HistoryArchiveCheck => "Check items in the archive first.", "请先在归档区勾选项目。", "請先在封存區勾選項目。";
    HistoryArchiveBusy => "Wait for the history update, then try again.", "请在历史库更新完成后重试。", "請在歷史庫更新完成後再試。";
    HistoryArchiveChanged => "The items or rules changed. Review them again.", "项目或规则已变更，请重新核对。", "項目或規則已變更，請重新核對。";
    HistoryArchiveFailed => "Couldn’t save archive changes. History and rules are unchanged.", "无法保存归档更改，历史库和规则未变。", "無法儲存封存變更，歷史庫和規則未變。";
    HistoryOrganizeHelp => "Sort the screenshot inbox, inspect screenshot metadata, audit the library and undo audit actions, manage projects, review auto-tag rules and window timelines, pick colors, manage palettes, watermark, compare or stitch screenshots, redact batches, group similar screenshots, review or undo screenshot cleanup, review OCR words, translate OCR text offline, open the OCR extraction workbench, extract a table or entities, find and replace OCR text, rename screenshots, undo replacements or renames, check integrity, view statistics, edit details, selections and tags, export, archive or back up and restore history.", "分拣截图收件箱、检查截图元数据、巡检截图库和撤销巡检操作、管理项目、查看自动标签规则和窗口时间线、取色、管理配色板、批量水印、多图拼版对比、拼接长图、批量打码、为近重复截图分组、清理近似截图或撤销清理、核对 OCR 词语、离线翻译 OCR 文字、打开 OCR 结构化提取工作台、提取表格或实体、查找替换 OCR 文字、重命名截图、撤销替换或重命名、检查完整性、查看统计、编辑详情、勾选和标签、导出、归档或备份与恢复历史库。", "分類截圖收件匣、檢查截圖中繼資料、巡檢截圖庫和復原巡檢操作、管理專案、檢視自動標籤規則和視窗時間軸、取色、管理調色盤、批次浮水印、多圖拼版對比、拼接長圖、批次打碼、為近似截圖分組、清理近似截圖或復原清理、核對 OCR 詞語、離線翻譯 OCR 文字、開啟 OCR 結構化擷取工作臺、擷取表格或實體、尋找與取代 OCR 文字、重新命名截圖、復原取代或重新命名、檢查完整性、檢視統計、編輯詳細資料、勾選和標籤、匯出、封存或備份與還原歷史庫。";
    HistoryExportNotes => "Export OCR Notes by Tag…", "按标签导出 OCR 笔记包…", "依標籤匯出 OCR 筆記包…";
    HistoryNotesTitle => "OCR Notes by Tag", "按标签分组的 OCR 笔记", "依標籤分組的 OCR 筆記";
    HistoryNotesNoTags => "No tagged screenshots in the library. Add a tag to a screenshot first.", "历史库中没有带标签的截图，请先给截图添加标签。", "歷史庫中沒有含標籤的截圖，請先為截圖加入標籤。";
    HistoryNotesEmpty => "Select at least one tag to preview OCR notes.", "请至少选择一个标签以预览 OCR 笔记。", "請至少選擇一個標籤以預覽 OCR 筆記。";
    HistoryNotesSelect => "Select one or more tags. Matching screenshots from the entire library, including the archive, will be grouped by tag.", "选择一个或多个标签。将按标签分组导出全库中命中的截图，包含归档项。", "選擇一個或多個標籤。將依標籤分組匯出全庫中符合的截圖，包含封存項目。";
    HistoryNotesReview => "Preview OCR Notes…", "预览 OCR 笔记…", "預覽 OCR 筆記…";
    HistoryNotesCounts => "Matched screenshots · {0}\nReady to export · {1}\nSkipped · {2}\nEach screenshot counts once here and appears under every selected tag it matches.", "命中截图 {0} 张\n可导出 {1} 张\n跳过 {2} 张\n总数按截图去重，各组分别列出匹配项。", "符合的截圖 {0} 張\n可匯出 {1} 張\n略過 {2} 張\n總數不重複計算，各組分別列出符合的項目。";
    HistoryNotesGroup => "{0} matched · {1} skipped", "命中 {0} 张 · 跳过 {1} 张", "符合 {0} 張 · 略過 {1} 張";
    HistoryNotesSkipped => "_Skipped because OCR text is missing or its source could not be verified._", "_已跳过，缺少 OCR 文字或无法核实源文件。_", "_已略過，缺少 OCR 文字或無法確認來源檔案。_";
    HistoryNotesNoText => "OCR text is missing or its source could not be verified. No folder will be created.", "缺少 OCR 文字或无法核实源文件，不会创建文件夹。", "缺少 OCR 文字或無法確認來源檔案，不會建立資料夾。";
    HistoryNotesChanged => "Screenshots or tags changed. Preview the notes again before exporting.", "截图或标签已更改，请重新预览笔记后再导出。", "截圖或標籤已變更，請重新預覽筆記後再匯出。";
    HistoryNotesConflict => "Multiple history entries share a matched screenshot’s file path. Refresh history before exporting notes.", "命中截图的文件路径对应多条历史记录，请刷新历史库后再导出笔记。", "符合的截圖檔案路徑對應多筆歷史記錄，請重新整理歷史庫後再匯出筆記。";
    HistoryNotesConfirm => "Confirm Export…", "确认导出…", "確認匯出…";
    HistoryNotesChoose => "Choose where to save the Markdown notes and index. An existing Lumora OCR folder will be preserved.", "请选择 Markdown 笔记和索引的保存位置。已有的 Lumora OCR 文件夹会保留。", "請選擇 Markdown 筆記與索引的儲存位置。既有的 Lumora OCR 資料夾會保留。";
    HistoryNotesSaved => "OCR notes saved", "OCR 笔记包已保存", "OCR 筆記包已儲存";
    HistoryNotesSummary => "{0} · {1} items · {2} groups · {3} skipped", "{0} · 已导出 {1} 项 · 共 {2} 组 · 跳过 {3} 项", "{0} · 已匯出 {1} 項 · 共 {2} 組 · 略過 {3} 項";
    HistoryNotesFailed => "Couldn’t save OCR notes. Check free space or choose another folder.", "无法保存 OCR 笔记包，请检查可用空间或换一个文件夹。", "無法儲存 OCR 筆記包，請檢查可用空間或改選其他資料夾。";
    HistoryNotesIncomplete => "Export failed. Check the destination for an incomplete Lumora OCR folder.", "导出失败，请检查目标目录中未完整写入的 Lumora OCR 文件夹。", "匯出失敗，請檢查目的地中未完整寫入的 Lumora OCR 資料夾。";
    HistoryStatistics => "Library Statistics…", "历史库统计…", "歷史庫統計…";
    HistoryIntegrity => "Check History Integrity…", "检查历史库完整性…", "檢查歷史庫完整性…";
    HistoryIntegrityTitle => "History integrity report", "历史库完整性报告", "歷史庫完整性報告";
    HistoryIntegrityScanning => "Scanning history files…", "正在扫描历史文件…", "正在掃描歷史檔案…";
    HistoryIntegritySummary => "Indexed items · {0}\nSave-folder files · {1}\nMissing files · {2}\nOrphan index rows · {3}\nOrphan files · {4}\nCorrupt metadata · {5}", "索引项目 {0}\n保存文件夹文件 {1}\n缺失文件 {2}\n孤儿索引行 {3}\n孤儿文件 {4}\n损坏元数据 {5}", "索引項目 {0}\n儲存資料夾檔案 {1}\n遺失檔案 {2}\n孤兒索引列 {3}\n孤兒檔案 {4}\n損毀中繼資料 {5}";
    HistoryIntegritySafe => "Safe repairs available · {0}", "可安全修复 {0} 项", "可安全修復 {0} 項";
    HistoryIntegrityDangerous => "Report only · {0}", "仅报告 {0} 项", "僅報告 {0} 項";
    HistoryIntegrityNoIssues => "No integrity issues were found.", "未发现完整性问题。", "未發現完整性問題。";
    HistoryIntegrityRepairDetail => "Safe repairs update only the index metadata or remove rows with no source file. Missing primary files and unindexed files are report-only and will not be deleted.", "安全修复只更新索引元数据，或移除已没有源文件的索引行。缺失主文件和未索引文件仅报告，不会删除。", "安全修復只更新索引中繼資料，或移除已沒有來源檔案的索引列。遺失主要檔案和未建立索引的檔案僅報告，不會刪除。";
    HistoryIntegrityRepair => "Repair Safe Items", "修复安全项", "修復安全項目";
    HistoryIntegrityRemove => "Remove index row", "移除索引行", "移除索引列";
    HistoryIntegrityUnlink => "Clear document link", "清除文档关联", "清除文件關聯";
    HistoryIntegrityRefresh => "Refresh metadata", "刷新元数据", "重新整理中繼資料";
    HistoryIntegrityReadOnly => "Report only", "仅报告", "僅報告";
    HistoryIntegrityConfirm => "Apply {0} index changes? Files will stay in place. Removed rows lose their tags and notes. Replaced images lose their cached OCR.", "确认执行 {0} 项索引修改？不会移动或删除文件。移除索引行会丢失该行标签与备注，已被替换的图片会清除旧 OCR 缓存。", "確認執行 {0} 項索引修改？不會移動或刪除檔案。移除索引列會失去該列標籤與備註，已被替換的圖片會清除舊 OCR 快取。";
    HistoryIntegrityDone => "History integrity repaired", "历史库完整性已修复", "歷史庫完整性已修復";
    HistoryIntegrityChanged => "History or files changed. Run the integrity check again.", "历史库或文件已变更，请重新运行完整性检查。", "歷史庫或檔案已變更，請重新執行完整性檢查。";
    HistoryIntegrityFailed => "Couldn’t save the integrity repairs. History was left unchanged.", "无法保存完整性修复，历史库未更改。", "無法儲存完整性修復，歷史庫未變更。";
    HistoryIntegrityBusy => "Wait for the current history update to finish, then try again.", "请等待当前历史更新完成后重试。", "請等待目前歷史更新完成後再試。";
    HistoryIntegrityMissing => "Missing file", "缺失文件", "遺失檔案";
    HistoryIntegrityOrphanIndex => "Orphan index row", "孤儿索引行", "孤兒索引列";
    HistoryIntegrityOrphanFile => "Orphan file", "孤儿文件", "孤兒檔案";
    HistoryIntegrityCorruptMetadata => "Corrupt metadata", "损坏元数据", "損毀中繼資料";
    HistoryStatsEmpty => "The library is empty. Take a screenshot to see statistics.", "历史库为空，截图后即可查看统计。", "歷史庫為空，截圖後即可檢視統計。";
    HistoryStatsTotals => "All items · {0}    Favorites · {1}    Archived · {2}", "全部项目 {0}　收藏 {1}　已归档 {2}", "全部項目 {0}　收藏 {1}　已封存 {2}";
    HistoryStatsScreenshots => "Screenshots · {0} (including archived)", "截图总数 {0}（含归档）", "截圖總數 {0}（含封存）";
    HistoryStatsCoverage => "Indexed screenshot OCR coverage · {0}% ({1}/{2})", "截图 OCR 覆盖率（按索引）{0}%（{1}/{2}）", "截圖 OCR 覆蓋率（依索引）{0}%（{1}/{2}）";
    HistoryStatsNoScreenshots => "No screenshots for OCR or monthly statistics.", "尚无截图，暂无 OCR 覆盖率和月度统计。", "尚無截圖，暫無 OCR 覆蓋率和每月統計。";
    HistoryStatsMonths => "Screenshots by month (local time)", "按月统计截图（本地时间）", "按月統計截圖（本機時間）";
    HistoryStatsTags => "Top {0} tags across the library", "全库热门标签（前 {0} 名）", "全庫熱門標籤（前 {0} 名）";
    HistoryStatsNoTags => "No tags yet", "暂无标签", "暫無標籤";
    HistoryStatsClose => "Close", "关闭", "關閉";
    HistoryStatsConflict => "Multiple entries share a file path. Refresh history before viewing statistics.", "多个项目的文件路径相同，请刷新历史库后再查看统计。", "多個項目的檔案路徑相同，請重新整理歷史庫後再檢視統計。";
    HistoryStatsDateError => "Couldn’t read a capture date for monthly statistics.", "无法读取截图日期，无法按月统计。", "無法讀取截圖日期，無法按月統計。";
    HistoryBackup => "Back Up History…", "备份历史库…", "備份歷史庫…";
    HistoryRestore => "Restore History…", "恢复历史库…", "還原歷史庫…";
    HistoryBackupName => "Lumora History.lumorabackup", "Lumora 历史库.lumorabackup", "Lumora 歷史庫.lumorabackup";
    HistoryBackupSaved => "History and files backed up", "历史库和文件已备份", "歷史庫和檔案已備份";
    HistoryBackupBusy => "Wait for the current history update to finish, then try again.", "请等待当前历史更新完成后重试。", "請等待目前的歷史更新完成後再試。";
    HistoryBackupEmpty => "The backup contains no items. History is unchanged.", "备份中没有条目，历史库未更改。", "備份中沒有項目，歷史庫未變更。";
    HistoryBackupVersion => "Unsupported backup or index version. History is unchanged.", "不支持此备份或索引版本，历史库未更改。", "不支援此備份或索引版本，歷史庫未變更。";
    HistoryBackupCorrupt => "Damaged or invalid history backup. History is unchanged.", "历史备份已损坏或格式无效，历史库未更改。", "歷史備份已損毀或格式無效，歷史庫未變更。";
    HistoryBackupRead => "Couldn’t read the backup or a source file. Check for missing files, links and access permissions.", "无法读取备份或源文件。请检查文件是否缺失、是否为链接及访问权限。", "無法讀取備份或來源檔案。請檢查檔案是否遺失、是否為連結及存取權限。";
    HistoryBackupWrite => "Couldn’t save changes. Check free space and write access.", "保存失败，请检查可用空间和写入权限。", "儲存失敗，請檢查可用空間和寫入權限。";
    HistoryBackupLive => "Choose a backup file separate from the active history index.", "请选择与当前历史索引不同的备份文件。", "請選擇與目前歷史索引不同的備份檔案。";
    HistoryBackupRollback => "The index is unchanged. Check the new Lumora Restore folder for files that couldn’t be removed.", "索引未更改。请检查新建的 Lumora Restore 文件夹中未能移除的文件。", "索引未變更。請檢查新建的 Lumora Restore 資料夾中未能移除的檔案。";
    HistoryBackupChanged => "History or a file changed. Refresh history and try again.", "历史库或文件已变更，请刷新历史库后重试。", "歷史庫或檔案已變更，請重新整理歷史庫後再試。";
    HistoryRestorePreview => "Current items · {0}\nBackup items · {1}\nConflicts · {2}\n\nMerge adds {3} items and keeps local entries with matching original file or document paths. Replace swaps the entire index. Both copy files to a new folder in your save location without overwriting originals.", "当前 {0} 项，备份 {1} 项，冲突 {2} 项。\n\n合并新增 {3} 项，原文件或文档路径冲突时保留本地项。覆盖会替换整个索引。两种方式均在保存位置新建文件夹存放副本，保留原文件。", "目前 {0} 項，備份 {1} 項，衝突 {2} 項。\n\n合併新增 {3} 項，原始檔案或文件路徑衝突時保留本機項目。覆寫會取代整個索引。兩種方式均在儲存位置新建資料夾存放副本，保留原始檔案。";
    HistoryRestoreMerge => "Merge", "合并", "合併";
    HistoryRestoreReplace => "Replace…", "覆盖…", "覆寫…";
    HistoryRestoreConfirm => "Replace the entire history index?", "覆盖整个历史索引？", "覆寫整個歷史索引？";
    HistoryRestoreReplaceDetail => "Replace {0} items with {1} from the backup and use its archive rules. Local metadata missing from the backup will be lost. Original files stay in place.", "将用备份中的 {1} 项替换当前 {0} 项并采用备份的归档规则。未备份的本地信息将丢失。原文件保留。", "將以備份中的 {1} 項取代目前 {0} 項並採用備份的封存規則。未備份的本機資訊將遺失。原始檔案保留。";
    HistoryRestoreOverwrite => "Replace Index", "覆盖索引", "覆寫索引";
    HistoryMerged => "New history items merged", "已合并新增历史条目", "已合併新增歷史項目";
    HistoryMergeUnchanged => "All backup paths already exist. Kept the local entries.", "备份路径均已存在，已保留本地条目。", "備份路徑皆已存在，已保留本機項目。";
    HistoryRestored => "History and files restored", "历史库和文件已恢复", "歷史庫和檔案已還原";
    HistoryExportPackage => "Export Screenshot Package…", "打包导出勾选截图…", "打包匯出勾選截圖…";
    HistoryPackageEmpty => "Check screenshots to export a package", "请先勾选要打包导出的截图", "請先勾選要打包匯出的截圖";
    HistoryPackageNoScreenshots => "No PNG screenshots checked. Recordings and documents are excluded.", "勾选项中没有 PNG 截图，录屏和文档不参与打包。", "勾選項目中沒有 PNG 截圖，錄影和文件不會打包。";
    HistoryPackagePending => "History edits are still saving. Try again when they finish.", "历史更改正在保存，请保存完成后重试。", "歷史變更正在儲存，請儲存完成後再試。";
    HistoryPackageBusy => "An export is in progress. Wait for it to finish.", "已有导出任务正在进行，请稍后再试。", "已有匯出工作正在進行，請稍後再試。";
    HistoryPackageChoose => "Choose where to create a Lumora folder for {0} screenshots, OCR text files and a JSON manifest with titles and notes. Skipped items · {1}. Names are numbered to avoid overwriting.", "请选择新建 Lumora 文件夹的位置。将导出 {0} 张截图、OCR 文本文件和含标题备注的 JSON 清单。跳过 {1} 项。同名时自动编号，已有内容不会被覆盖。", "請選擇新增 Lumora 資料夾的位置。將匯出 {0} 張截圖、OCR 文字檔和含標題備註的 JSON 清單。略過 {1} 項。同名時自動編號，既有內容不會被覆寫。";
    HistoryPackageSaved => "Screenshot package saved", "截图包已保存", "截圖包已儲存";
    HistoryPackageSummary => "{0} · {1} saved · {2} renamed · {3} without text · {4} skipped", "{0} · 已保存 {1} 张 · 重命名 {2} 张 · 无文字 {3} 张 · 跳过 {4} 项", "{0} · 已儲存 {1} 張 · 重新命名 {2} 張 · 無文字 {3} 張 · 略過 {4} 項";
    HistoryPackageSource => "A screenshot changed or is unreadable. Refresh history and try again.", "截图已更改或无法读取，请刷新历史后重试。", "截圖已變更或無法讀取，請重新整理歷史後再試。";
    HistoryPackageDestination => "Couldn’t save the package. Check free space or choose another folder.", "无法保存截图包，请检查可用空间或换一个文件夹。", "無法儲存截圖包，請檢查可用空間或改選其他資料夾。";
    HistoryPackageIncomplete => "Export failed. Check the destination for an incomplete Lumora folder.", "导出失败，请检查目标目录中未完整写入的 Lumora 文件夹。", "匯出失敗，請檢查目的地中未完整寫入的 Lumora 資料夾。";
    HistoryEditDetails => "Edit Title and Note…", "编辑标题与备注…", "編輯標題與備註…";
    HistoryDetailsTitle => "Edit details for {0}", "编辑「{0}」的详细信息", "編輯「{0}」的詳細資料";
    HistoryDetailsHelp => "Leave the title blank to display the file name. Clear the note and save to remove it. Both fields are searchable in History.", "标题留空时显示文件名。清空备注并保存即可移除备注。两项均可在历史窗口中搜索。", "標題留空時顯示檔名。清空備註並儲存即可移除備註。兩項都可在歷史視窗中搜尋。";
    HistoryCustomTitle => "Custom title", "自定义标题", "自訂標題";
    HistoryNote => "Note", "备注", "備註";
    HistoryDetailsOne => "Check exactly one item to edit its title and note.", "请只勾选一项，再编辑标题和备注。", "請只勾選一個項目，再編輯標題和備註。";
    HistoryDetailsSaved => "Title and note saved", "标题与备注已保存", "標題與備註已儲存";
    HistoryDetailsFailed => "Couldn’t save the title and note.", "无法保存标题与备注。", "無法儲存標題與備註。";
    HistoryDetailsStale => "This item changed or was removed. Check History before editing again.", "项目已更改或移除，请检查历史记录后再编辑。", "項目已變更或移除，請檢查歷史記錄後再編輯。";
    HistoryInvertSelection => "Invert Selection", "反选", "反向選取";
    HistoryCheckUntagged => "Check Untagged Only", "只勾选无标签项", "只勾選無標籤項目";
    HistoryCheckUntaggedNone => "All results have tags. Your selection is unchanged.", "当前结果均有标签，勾选范围未变。", "目前結果都有標籤，勾選範圍未變。";
    HistoryClearCheckedTags => "Clear Tags on Checked Items…", "清空勾选项标签…", "清除勾選項目的標籤…";
    HistoryClearTagsTitle => "Clear all tags on checked items ({0})?", "清空 {0} 个勾选项的全部标签？", "清除 {0} 個勾選項目的所有標籤？";
    HistoryClearTagsDetail => "Only checked results with tags are included across all pages. Files and favorites stay unchanged. Captures or tags changed since this preview will be skipped.", "仅处理各页筛选结果中有标签的勾选项。文件和收藏状态保持不变。预览后内容或标签有变的项目将跳过。", "只處理各頁篩選結果中有標籤的勾選項目。檔案和最愛狀態保持不變。預覽後內容或標籤有變的項目會略過。";
    HistoryConfirmClearTags => "Clear Tags", "清空标签", "清除標籤";
    HistoryClearTagsNone => "Check items before clearing their tags.", "请先勾选要清空标签的项目。", "請先勾選要清除標籤的項目。";
    HistoryClearTagsUntagged => "No checked items have tags.", "勾选项均无标签。", "勾選項目都沒有標籤。";
    HistoryTagsCleared => "Tags cleared from checked items", "已清空勾选项的标签", "已清除勾選項目的標籤";
    HistoryClearTagsUnchanged => "No tags cleared. Review the current results.", "未清空标签，请检查当前结果。", "未清除標籤，請檢查目前結果。";
    HistoryDeselectAll => "Deselect All", "取消全选", "取消全選";
    HistorySelectItem => "Select this capture", "选择此项目", "選擇此項目";
    HistoryExport => "Export…", "导出…", "匯出…";
    HistoryFavoriteSelected => "Favorite Selected ({0})", "收藏所选（{0}）", "加入所選最愛（{0}）";
    HistoryUnfavoriteSelected => "Unfavorite Selected ({0})", "取消所选收藏（{0}）", "取消所選最愛（{0}）";
    HistoryFavoriteSelectedHelp => "Add checked items on all pages to Favorites. The count excludes items already in Favorites.", "收藏所有页面的勾选项。计数不含已收藏的项目。", "將所有頁面勾選的項目加入最愛。計數不含已加入最愛的項目。";
    HistoryUnfavoriteSelectedHelp => "Remove checked items on all pages from Favorites.", "取消收藏所有页面的勾选项。", "從最愛移除所有頁面勾選的項目。";
    HistoryFavoriteNone => "Check at least one item to change Favorites.", "请至少勾选一项再更改收藏状态。", "請至少勾選一個項目再變更最愛狀態。";
    HistoryUnfavoriteChecked => "Unfavorite Checked ({0})", "取消收藏勾选项（{0}）", "從最愛移除勾選項目（{0}）";
    HistoryUnfavoriteCheckedHelp => "Remove only starred, checked items that match the current filters across all pages.", "仅取消收藏所有页面中符合当前筛选且已收藏的勾选项。", "只從最愛移除所有頁面中符合目前篩選條件且已加入最愛的勾選項目。";
    HistoryUnfavoriteCheckedNone => "Check at least one item to remove it from Favorites.", "请先勾选要取消收藏的项目。", "請先勾選要從最愛移除的項目。";
    HistoryUnfavoriteCheckedNoMatches => "No items match the current filters. Favorites are unchanged.", "当前筛选无匹配项，收藏状态未变。", "目前沒有符合篩選條件的項目，最愛狀態未變。";
    HistoryUnfavoriteCheckedNoFavorites => "None of the checked items are in Favorites.", "勾选项均未收藏。", "勾選的項目均未加入最愛。";
    HistoryFavoritesAdded => "Added to Favorites", "已收藏", "已加入最愛";
    HistoryFavoritesRemoved => "Removed from Favorites", "已取消收藏", "已從最愛移除";
    HistoryFavoritesUnchanged => "Favorites unchanged", "收藏状态未变", "最愛狀態未變";
    HistoryFavoritesChangedCount => "Items changed: {0}", "实际更改了 {0} 项", "實際變更了 {0} 項";
    HistoryCopyList => "Copy List", "复制清单", "複製清單";
    HistoryCopyListHelp => "Copy selected file names as a Markdown list grouped by favorite status.", "将所选文件名按是否收藏分组，复制为 Markdown 清单。", "將所選檔案名稱依是否加入最愛分組，複製為 Markdown 清單。";
    HistoryCopyListNone => "Select captures to copy a Markdown list grouped by favorite status.", "请勾选项目以复制按收藏状态分组的 Markdown 清单。", "請勾選項目以複製依最愛狀態分組的 Markdown 清單。";
    HistoryListFavorites => "Favorites ({0})", "已收藏（{0}）", "已加入最愛（{0}）";
    HistoryListOthers => "Not in Favorites ({0})", "未收藏（{0}）", "未加入最愛（{0}）";
    HistoryListCopied => "Markdown list copied", "已复制 Markdown 清单", "已複製 Markdown 清單";
    HistoryListSummary => "{0} total · {1} in Favorites · {2} not in Favorites", "共 {0} 项 · 已收藏 {1} 项 · 未收藏 {2} 项", "共 {0} 項 · 已加入最愛 {1} 項 · 未加入最愛 {2} 項";
    HistoryOverviewTitle => "Capture History Summary", "截图历史概览", "截圖歷史概覽";
    HistoryOverviewMetric => "Metric", "指标", "指標";
    HistoryOverviewLibrary => "Before filtering", "筛选前", "篩選前";
    HistoryOverviewFiltered => "Current filter", "当前筛选", "目前篩選";
    HistoryOverviewUntagged => "Untagged matches", "当前筛选的无标签项目", "目前篩選的無標籤項目";
    HistoryOverviewNoText => "Matches without text", "当前筛选的无文字项目", "目前篩選的無文字項目";
    HistoryOverviewUntaggedNoText => "Untagged matches without text", "当前筛选的无标签且无文字项目", "目前篩選的無標籤且無文字項目";
    HistoryOverviewTotal => "Total", "总数", "總數";
    HistoryOverviewFavorites => "Favorites", "收藏数", "最愛數";
    HistoryOverviewOcr => "OCR text", "有 OCR 文本", "有 OCR 文字";
    HistoryOverviewTags => "Distinct tags", "标签种类", "標籤種類";
    HistoryOverviewRecent7 => "Last 7 days (local calendar)", "最近 7 天（本地日历）", "最近 7 天（本地日曆）";
    HistoryOverviewLine => "{0}: {1} · {2}: {3} · {4}: {5} · {6}: {7} · {8}: {9}", "{0}：{1} · {2}：{3} · {4}：{5} · {6}：{7} · {8}：{9}", "{0}：{1} · {2}：{3} · {4}：{5} · {6}：{7} · {8}：{9}";
    HistoryOverviewCopy => "Copy Summary", "复制摘要", "複製摘要";
    HistoryOverviewCopyHelp => "Copy statistics for this section before and after filtering as Markdown.", "将当前分区筛选前后的统计复制为 Markdown。", "將目前分區篩選前後的統計複製為 Markdown。";
    HistoryOverviewCopyNone => "No filtered captures to copy", "当前筛选没有可复制的项目", "目前篩選沒有可複製的項目";
    HistoryCopyFilteredOcr => "Copy OCR List", "复制 OCR 清单", "複製 OCR 清單";
    HistoryCopyVisibleText => "Copy Results Text", "复制结果文字", "複製結果文字";
    HistoryCopyVisibleTextHelp => "Copy indexed OCR text from all filtered pages in display order, separated by blank lines. Skip captures without text. No selection needed.", "按显示顺序复制筛选后所有页面的 OCR 索引文字，用空行分隔，跳过无文字的项目。无需勾选。", "依顯示順序複製篩選後所有頁面的 OCR 索引文字，以空行分隔，略過無文字的項目。無須勾選。";
    HistoryVisibleTextCopied => "OCR text copied from results", "已复制筛选结果的 OCR 文字", "已複製篩選結果的 OCR 文字";
    HistoryCopyFilteredOcrHelp => "Copy every filtered result across all pages as Markdown with its local date, file name and indexed OCR text. No selection needed.", "将当前筛选的所有结果（含后续页面）复制为 Markdown，包含本地日期、文件名和已索引的 OCR 文字，无需勾选。", "將目前篩選的所有結果（含後續頁面）複製為 Markdown，包含本地日期、檔名和已建立索引的 OCR 文字，無需勾選。";
    HistoryFilteredOcrMissing => "_No OCR text._", "_无 OCR 文字。_", "_無 OCR 文字。_";
    HistoryFilteredOcrEmpty => "No OCR text in the filtered results", "当前筛选结果均无 OCR 文字", "目前篩選結果均無 OCR 文字";
    HistoryFilteredOcrCopied => "OCR list copied as Markdown", "已将 OCR 清单复制为 Markdown", "已將 OCR 清單複製為 Markdown";
    HistoryCopySelectedOcr => "Copy Checked OCR List", "复制勾选 OCR 清单", "複製勾選 OCR 清單";
    HistoryCopySelectedOcrHelp => "Copy only checked items in display order as Markdown with file names, UTC times, tags, favorites and OCR text. Recordings and items without text get placeholders.", "仅按显示顺序将勾选项复制为 Markdown，包含文件名、UTC 时间、标签、收藏状态和 OCR 文字。录屏和无文字项会保留并标明原因。", "僅依顯示順序將勾選項目複製為 Markdown，包含檔名、UTC 時間、標籤、最愛狀態和 OCR 文字。錄影和無文字項目會保留並標明原因。";
    HistorySelectedOcrNone => "Check at least one item to copy an OCR list.", "请至少勾选一项以复制 OCR 清单。", "請至少勾選一個項目以複製 OCR 清單。";
    HistorySelectedOcrCopied => "OCR list copied for checked items", "已复制勾选项的 OCR 清单", "已複製勾選項目的 OCR 清單";
    HistoryExportSelectedMarkdown => "Export Checked Items as Markdown…", "将勾选项导出为 Markdown…", "將勾選項匯出為 Markdown…";
    HistoryExportSelectedMarkdownHelp => "Save checked items from all filtered pages in display order as Markdown with file names, UTC times, tags, favorite status and full indexed OCR text. Recordings and items without text keep placeholders.", "按显示顺序将筛选后各页的勾选项保存为 Markdown，包含文件名、UTC 时间、标签、收藏状态和完整的已索引 OCR 文字。录屏和无文字项会保留占位说明。", "依顯示順序將篩選後各頁勾選的項目儲存為 Markdown，包含檔名、UTC 時間、標籤、最愛狀態和完整的已建立索引 OCR 文字。錄影和沒有文字的項目會保留佔位說明。";
    HistoryExportSelectedMarkdownNone => "Check at least one item to export as Markdown. No file was written.", "请至少勾选一项再导出 Markdown。未写入文件。", "請至少勾選一個項目再匯出 Markdown。未寫入檔案。";
    HistoryExportSelectedMarkdownNoMatches => "No items match the current filters. No Markdown file was written.", "当前筛选无匹配项，未写入 Markdown 文件。", "目前沒有符合篩選條件的項目，未寫入 Markdown 檔案。";
    HistorySelectedMarkdownDefaultName => "Lumora Checked Items.md", "Lumora 勾选项.md", "Lumora 勾選項目.md";
    HistorySelectedMarkdownExported => "Markdown file saved", "已保存 Markdown 文件", "已儲存 Markdown 檔案";
    HistorySelectedMarkdownExportFailed => "Couldn’t save the Markdown file.", "无法保存 Markdown 文件。", "無法儲存 Markdown 檔案。";
    HistoryExportSelectedTsv => "Export Checked Items as TSV…", "将勾选项导出为 TSV…", "將勾選項匯出為 TSV…";
    HistoryExportSelectedTsvHelp => "Save checked items from all filtered pages in display order as TSV. The file has a header and columns for file names, UTC times, tags, favorite status and full indexed OCR text. Tabs and line breaks are escaped.", "按显示顺序将筛选后各页的勾选项保存为 TSV。文件包含表头、文件名、UTC 时间、标签、收藏状态和完整的已索引 OCR 文字，制表符和换行符会转义。", "依顯示順序將篩選後各頁勾選的項目儲存為 TSV。檔案包含欄名、檔名、UTC 時間、標籤、最愛狀態和完整的已建立索引 OCR 文字，定位字元和換行字元會逸出。";
    HistoryExportSelectedTsvNone => "Check at least one item to export as TSV. No file was written.", "请至少勾选一项再导出 TSV。未写入文件。", "請至少勾選一個項目再匯出 TSV。未寫入檔案。";
    HistoryExportSelectedTsvNoMatches => "No items match the current filters. No TSV file was written.", "当前筛选无匹配项，未写入 TSV 文件。", "目前沒有符合篩選條件的項目，未寫入 TSV 檔案。";
    HistorySelectedTsvDefaultName => "Lumora Checked Items.tsv", "Lumora 勾选项.tsv", "Lumora 勾選項目.tsv";
    HistorySelectedTsvExported => "TSV file saved", "已保存 TSV 文件", "已儲存 TSV 檔案";
    HistorySelectedTsvExportFailed => "Couldn’t save the TSV file.", "无法保存 TSV 文件。", "無法儲存 TSV 檔案。";
    HistoryCopySelectedJson => "Copy Checked Items as JSON", "将勾选项复制为 JSON", "將勾選項目複製為 JSON";
    HistoryCopySelectedJsonHelp => "Copy checked items across all pages in display order as JSON with file names, UTC times, tags, favorite status and OCR summaries of up to 160 characters.", "按显示顺序将所有页面的勾选项复制为 JSON，包含文件名、UTC 时间、标签、收藏状态和最多 160 个字符的 OCR 摘要。", "依顯示順序將所有頁面勾選的項目複製為 JSON，包含檔名、UTC 時間、標籤、最愛狀態和最多 160 個字元的 OCR 摘要。";
    HistorySelectedJsonNone => "Check at least one item to copy a JSON list.", "请至少勾选一项以复制 JSON 清单。", "請至少勾選一個項目以複製 JSON 清單。";
    HistorySelectedJsonCopied => "JSON list copied", "已复制 JSON 清单", "已複製 JSON 清單";
    HistoryExportSelectedJson => "Export Checked Items as JSON…", "将勾选项导出为 JSON…", "將勾選項目匯出為 JSON…";
    HistoryExportSelectedJsonHelp => "Save checked items from all filtered pages in display order. The JSON array includes file names, UTC times, tags, favorite status and OCR summaries of up to 160 characters.", "按显示顺序保存筛选后各页的勾选项。JSON 数组包含文件名、UTC 时间、标签、收藏状态和最多 160 个字符的 OCR 摘要。", "依顯示順序儲存篩選後各頁勾選的項目。JSON 陣列包含檔名、UTC 時間、標籤、最愛狀態和最多 160 個字元的 OCR 摘要。";
    HistoryExportSelectedJsonNone => "Check at least one item to export as JSON. No file was written.", "请至少勾选一项再导出 JSON。未写入文件。", "請至少勾選一個項目再匯出 JSON。未寫入檔案。";
    HistoryExportSelectedJsonNoMatches => "No items match the current filters. No JSON file was written.", "当前筛选无匹配项，未写入 JSON 文件。", "目前沒有符合篩選條件的項目，未寫入 JSON 檔案。";
    HistorySelectedJsonDefaultName => "Lumora Checked Items.json", "Lumora 勾选项.json", "Lumora 勾選項目.json";
    HistorySelectedJsonExported => "JSON file saved", "已保存 JSON 文件", "已儲存 JSON 檔案";
    HistorySelectedJsonExportFailed => "Couldn’t save the JSON file.", "无法保存 JSON 文件。", "無法儲存 JSON 檔案。";
    HistoryCopySelectedTsv => "Copy Checked Items as TSV", "将勾选项复制为 TSV", "將勾選項目複製為 TSV";
    HistoryCopySelectedTsvHelp => "Copy checked items across all pages in display order as TSV with a header, file names, UTC times, tags, favorite status and full indexed OCR text. Tabs and line breaks are escaped.", "按显示顺序将所有页面的勾选项复制为带表头的 TSV，包含文件名、UTC 时间、标签、收藏状态和完整的已索引 OCR 文字。制表符和换行符会转义。", "依顯示順序將所有頁面勾選的項目複製為含欄名的 TSV，包含檔名、UTC 時間、標籤、最愛狀態和完整的已索引 OCR 文字。定位字元和換行字元會逸出。";
    HistorySelectedTsvNone => "Check at least one item to copy as TSV. The clipboard is unchanged.", "请至少勾选一项再复制为 TSV。剪贴板内容未变。", "請至少勾選一個項目再複製為 TSV。剪貼簿內容未變。";
    HistorySelectedTsvNoMatches => "No items match the current filters. Nothing was copied as TSV.", "当前筛选无匹配项，未复制 TSV，剪贴板内容未变。", "目前沒有符合篩選條件的項目，未複製 TSV，剪貼簿內容未變。";
    HistorySelectedTsvCopied => "TSV list copied", "已复制 TSV 清单", "已複製 TSV 清單";
    HistoryCopySelectedCsv => "Copy Checked Items as CSV", "将勾选项复制为 CSV", "將勾選項目複製為 CSV";
    HistoryCopySelectedCsvHelp => "Copy checked items across all filtered pages in display order as CSV with a header, file names, UTC times, tags, favorite status and full indexed OCR text. Line breaks stay in their cells. A leading apostrophe guards against formulas.", "按显示顺序将筛选后各页的勾选项复制为带表头的 CSV，包含文件名、UTC 时间、标签、收藏状态和完整的已索引 OCR 文字。单元格内保留换行，可能被识别为公式的内容会在开头加单引号。", "依顯示順序將篩選後各頁勾選的項目複製為含欄名的 CSV，包含檔名、UTC 時間、標籤、最愛狀態和完整的已索引 OCR 文字。儲存格內保留換行，可能被辨識為公式的內容會在開頭加單引號。";
    HistorySelectedCsvNone => "Check at least one item to copy as CSV. The clipboard is unchanged.", "请至少勾选一项再复制为 CSV。剪贴板内容未变。", "請至少勾選一個項目再複製為 CSV。剪貼簿內容未變。";
    HistorySelectedCsvNoMatches => "No items match the current filters. No CSV was copied. The clipboard is unchanged.", "当前筛选无匹配项，未复制 CSV，剪贴板内容未变。", "目前沒有符合篩選條件的項目，未複製 CSV，剪貼簿內容未變。";
    HistorySelectedCsvCopied => "CSV list copied", "已复制 CSV 清单", "已複製 CSV 清單";
    HistoryExportSelectedCsv => "Export Checked Items as CSV…", "将勾选项导出为 CSV…", "將勾選項目匯出為 CSV…";
    HistoryExportSelectedCsvHelp => "Save checked items from all filtered pages in display order. The CSV includes a header, file names, UTC times, tags, favorite status and full indexed OCR text.", "按显示顺序保存筛选后各页的勾选项。CSV 包含表头、文件名、UTC 时间、标签、收藏状态和完整的已索引 OCR 文字。", "依顯示順序儲存篩選後各頁勾選的項目。CSV 包含欄名、檔名、UTC 時間、標籤、最愛狀態和完整的已索引 OCR 文字。";
    HistoryExportSelectedCsvNone => "Check at least one item to export as CSV. No file was written.", "请至少勾选一项再导出 CSV。未写入文件。", "請至少勾選一個項目再匯出 CSV。未寫入檔案。";
    HistoryExportSelectedCsvNoMatches => "No items match the current filters. No CSV file was written.", "当前筛选无匹配项，未写入 CSV 文件。", "目前沒有符合篩選條件的項目，未寫入 CSV 檔案。";
    HistorySelectedCsvDefaultName => "Lumora Checked Items.csv", "Lumora 勾选项.csv", "Lumora 勾選項目.csv";
    HistorySelectedCsvExported => "CSV file saved", "已保存 CSV 文件", "已儲存 CSV 檔案";
    HistorySelectedCsvExportFailed => "Couldn’t save the CSV file.", "无法保存 CSV 文件。", "無法儲存 CSV 檔案。";
    HistoryCopySelectedPaths => "Copy Checked File Paths", "复制勾选项文件路径", "複製勾選項目檔案路徑";
    HistoryCopySelectedPathsHelp => "Copy full paths for checked items across all filtered pages in display order, one per line. Backslashes, tabs and line breaks are escaped.", "按显示顺序复制筛选后各页勾选项的完整文件路径，每行一条。反斜杠、制表符和换行符会转义。", "依顯示順序複製篩選後各頁勾選項目的完整檔案路徑，每行一條。反斜線、定位字元和換行字元會逸出。";
    HistorySelectedPathsNone => "Check at least one item to copy file paths. The clipboard is unchanged.", "请至少勾选一项再复制文件路径。剪贴板内容未变。", "請至少勾選一個項目再複製檔案路徑。剪貼簿內容未變。";
    HistorySelectedPathsNoMatches => "No items match the current filters. No file paths were copied. The clipboard is unchanged.", "当前筛选无匹配项，未复制文件路径，剪贴板内容未变。", "目前沒有符合篩選條件的項目，未複製檔案路徑，剪貼簿內容未變。";
    HistorySelectedPathsCopied => "File paths copied", "已复制文件路径", "已複製檔案路徑";
    HistoryOcrFavorite => "★ Favorite", "★ 已收藏", "★ 已加入最愛";
    HistoryOcrNotFavorite => "☆ Not in Favorites", "☆ 未收藏", "☆ 未加入最愛";
    HistoryOcrTags => "Tags", "标签", "標籤";
    HistoryOcrRecording => "_Recording. OCR is unavailable._", "_录屏不支持 OCR。_", "_錄影不支援 OCR。_";
    HistoryOverviewCopied => "History summary copied", "已复制历史摘要", "已複製歷史摘要";
    HistoryOverviewNoLibrary => "No items in this section", "当前分区暂无项目", "目前分區暫無項目";
    HistoryOverviewNoResults => "No captures match the current filters", "当前筛选没有匹配项目", "目前篩選沒有符合項目";
    HistoryOverviewSummary => "{0} before filtering · {1} in the current filter", "筛选前 {0} 项 · 当前筛选 {1} 项", "篩選前 {0} 項 · 目前篩選 {1} 項";
    HistoryExportOcr => "Export OCR Markdown…", "导出 OCR Markdown…", "匯出 OCR Markdown…";
    HistoryCopyOcr => "Copy OCR", "复制 OCR", "複製 OCR";
    HistoryCopyOcrHelp => "Copy the selected screenshots’ indexed text as Markdown in display order. Skip screenshots without text.", "按显示顺序将所选截图已索引的文字复制为 Markdown，跳过无文字的截图。", "依顯示順序將所選截圖已建立索引的文字複製為 Markdown，略過沒有文字的截圖。";
    HistoryOcrCopied => "OCR Markdown copied", "已复制 OCR Markdown", "已複製 OCR Markdown";
    HistoryOcrNothingToCopy => "No screenshot text to copy", "没有可复制的截图文字", "沒有可複製的截圖文字";
    HistoryOcrMarkdownTitle => "OCR Export", "OCR 导出", "OCR 匯出";
    HistoryOcrCaptured => "Captured", "截图时间", "擷取時間";
    HistoryOcrSourceApp => "Source app", "来源应用", "來源應用程式";
    HistoryOcrWindow => "Window title", "窗口标题", "視窗標題";
    HistoryOcrMarkdownMissing => "_Skipped because no OCR text is available._", "_没有可用的 OCR 文字，已跳过。_", "_沒有可用的 OCR 文字，已略過。_";
    HistoryOcrSummary => "{0} with OCR · {1} skipped", "含 OCR 文字 {0} 项 · 已跳过 {1} 项", "含 OCR 文字 {0} 項 · 已略過 {1} 項";
    HistoryOcrSelectHint => "Select captures", "请勾选项目", "請勾選項目";
    HistoryOcrHelp => "Save the selected captures’ OCR text in one Markdown file.", "将所选项目的 OCR 文字保存为一个 Markdown 文件。", "將所選項目的 OCR 文字儲存為一個 Markdown 檔案。";
    HistoryOcrDefaultName => "Lumora OCR Export.md", "Lumora OCR 导出.md", "Lumora OCR 匯出.md";
    HistoryOcrNone => "Select captures to copy or export OCR text", "请勾选项目以复制或导出 OCR 文字", "請勾選項目以複製或匯出 OCR 文字";
    HistoryOcrExported => "OCR Markdown exported", "OCR Markdown 已导出", "OCR Markdown 已匯出";
    HistoryOcrExportFailed => "Couldn’t save the OCR Markdown file", "无法保存 OCR Markdown 文件", "無法儲存 OCR Markdown 檔案";
    ExportQueue => "Export Queue…", "导出队列…", "匯出佇列…";
    ExportProgress => "Export Queue ({0}/{1})…", "导出队列（{0}/{1}）…", "匯出佇列（{0}/{1}）…";
    ExportChoose => "Choose a folder for {0} captures and a JSON manifest with file names, capture times, tags and OCR text. Skipped {1}. Editable documents and sidecars are excluded. Existing files are kept.", "为 {0} 项截图或录屏及 JSON 清单选择文件夹。清单含文件名、拍摄时间、标签和 OCR 文字。已跳过 {1} 项。不导出可编辑文档和附属文件，保留已有文件。", "為 {0} 項截圖或錄影及 JSON 清單選擇資料夾。清單含檔名、拍攝時間、標籤和 OCR 文字。已略過 {1} 項。不匯出可編輯文件和附屬檔案，保留現有檔案。";
    ExportPrompt => "Export", "导出", "匯出";
    ExportNone => "Select saved screenshots or recordings to export", "请选择已保存的截图或录屏进行导出", "請選擇已儲存的截圖或錄影進行匯出";
    ExportAdded => "Added to the export queue", "已加入导出队列", "已加入匯出佇列";
    ExportEmpty => "Select captures in Capture History and choose Export.", "请在截图历史中选择项目，然后点按“导出”。", "請在截圖歷史中選擇項目，然後按一下「匯出」。";
    ExportRunning => "Processed {0} of {1}. Cancelling keeps completed files and stops remaining copies and unfinished manifests.", "已处理 {0}/{1} 项。取消会保留已完成的文件，停止剩余复制并丢弃未完成的清单。", "已處理 {0}/{1} 項。取消會保留已完成的檔案，停止剩餘複製並捨棄未完成的清單。";
    ExportCancel => "Cancel Remaining", "取消剩余任务", "取消剩餘工作";
    ExportRetry => "Retry Failed…", "重试失败项…", "重試失敗項目…";
    ExportSummary => "Saved {0} · Failed {1} · Cancelled {2}", "已保存 {0} · 失败 {1} · 已取消 {2}", "已儲存 {0} · 失敗 {1} · 已取消 {2}";
    ExportDone => "Export queue finished", "导出队列已完成", "匯出佇列已完成";
    ExportFailed => "Some exports failed. See Export Queue for details.", "部分项目导出失败，请在导出队列中查看详情。", "部分項目匯出失敗，請在匯出佇列中查看詳細資訊。";
    ExportCancelled => "Export cancelled. Completed files were kept.", "已取消导出，已完成的文件已保留。", "已取消匯出，已完成的檔案已保留。";
    ExportManifestSaved => "Saved the export manifest to {0}", "导出清单已保存到 {0}", "匯出清單已儲存至 {0}";
    ExportManifestWarning => "Couldn’t save an export manifest. See Export Queue for details.", "导出清单保存失败，请在导出队列中查看详情。", "匯出清單儲存失敗，請在匯出佇列中查看詳細資訊。";
    ExportManifestFailed => "Couldn’t write the manifest in {0}. Completed copies were kept. Check folder permissions and free space.", "无法在 {0} 中写入清单。已保留完成的副本，请检查文件夹权限和可用空间。", "無法在 {0} 中寫入清單。已保留完成的副本，請檢查資料夾權限和可用空間。";
    ExportManifestCancelled => "No manifest was saved for the cancelled batch.", "已取消的批次未生成清单。", "已取消的批次未產生清單。";
    ExportSourceFailed => "Couldn’t read {0}. If the original changed, refresh Capture History and select it again.", "无法读取 {0}。如果原文件已更改，请刷新截图历史并重新选择。", "無法讀取 {0}。若原始檔已變更，請重新整理截圖歷史並再次選取。";
    ExportDestinationFailed => "Couldn’t save {0}. Choose a writable folder with enough space and hard link support.", "无法保存 {0}。请选择可写、空间充足且支持硬链接的文件夹。", "無法儲存 {0}。請選擇可寫入、空間足夠且支援硬式連結的資料夾。";
    ExportReveal => "Show Last Export in Finder", "在访达中显示最后导出的文件", "在訪達中顯示最後匯出的檔案";
    HistoryTrashSelected => "Move Selected to Trash…", "将所选项目移到废纸篓…", "將所選項目移到垃圾桶…";
    HistoryEmptyTitle => "No captures yet", "还没有截图或录屏", "還沒有截圖或錄影";
    HistoryEmptyDetail => "Screenshots and recordings you save appear here.", "保存的截图和录屏会显示在这里。", "儲存的截圖和錄影會顯示在這裡。";
    HistoryNoMatches => "Nothing matches your search", "没有符合搜索条件的项目", "沒有符合搜尋條件的項目";
    HistoryNoFilterMatches => "No captures in this view", "当前视图中没有项目", "目前檢視中沒有項目";
    HistoryLoading => "Loading history", "正在载入历史记录", "正在載入歷史記錄";
    HistoryReopen => "Open in Editor", "在编辑器中打开", "在編輯器中開啟";
    HistoryCopyText => "Copy Text (⌘⇧C)", "复制文字 (⌘⇧C)", "複製文字 (⌘⇧C)";
    HistoryTextChanged => "The capture changed. Try copying again after history refreshes.", "截图已更改，请在历史刷新后重新复制。", "截圖已變更，請在歷史重新整理後再複製。";
    HistoryPlay => "Play", "播放", "播放";
    HistoryShowInFinder => "Show in Finder", "在访达中显示", "在訪達中顯示";
    HistoryDuplicates => "Find Duplicates…", "查找重复截图…", "尋找重複截圖…";
    HistoryNear => "Group Similar Screenshots…", "近重复截图分组…", "近似截圖分組…";
    CleanupMenu => "Similar Screenshot Cleanup…", "近似截图清理助手…", "近似截圖清理助手…";
    CleanupUndo => "Undo Last Screenshot Cleanup…", "撤销上次截图清理…", "復原上次截圖清理…";
    CleanupScores => "Lowest similarities · image {0}% · OCR text {1}%", "组内最低相似度 · 画面 {0}% · OCR 文字 {1}%", "組內最低相似度 · 畫面 {0}% · OCR 文字 {1}%";
    CleanupVisual => "Lowest image similarity · {0}%. Some screenshots have too little OCR text to compare.", "组内最低画面相似度为 {0}%。部分截图的 OCR 文字不足，无法比较。", "組內最低畫面相似度為 {0}%。部分截圖的 OCR 文字不足，無法比較。";
    CleanupSharpest => "Sharpest edges · #{0}", "保留最清晰的截图 · 第 {0} 张", "保留最清晰的截圖 · 第 {0} 張";
    CleanupRule => "Choose which screenshot to keep. Review the checked items before moving them to Trash. Favorites and tagged screenshots stay protected ({0}).", "选择要保留的截图。移到废纸篓前，请核对勾选项。收藏和带标签的截图始终受保护（{0} 张）。", "選擇要保留的截圖。移到垃圾桶前，請核對勾選項目。收藏和有標籤的截圖始終受到保護（{0} 張）。";
    CleanupNone => "No matching screenshots found outside the archive. Cleanup checks image similarity and available OCR text.", "在未归档截图中，按画面和已有 OCR 文字未找到相似项。", "在未封存截圖中，依畫面和現有 OCR 文字找不到相似項目。";
    CleanupUndoHint => "Use Undo Last Screenshot Cleanup before quitting Lumora or running another cleanup. You can also put files back from the Finder Trash.", "退出 Lumora 或再次清理前，可使用「撤销上次截图清理」。也可从访达的废纸篓放回文件。", "結束 Lumora 或再次清理前，可使用「復原上次截圖清理」。也可從 Finder 的垃圾桶放回檔案。";
    CleanupMoved => "Moved to Trash · {0} screenshots", "已移到废纸篓 · {0} 张截图", "已移到垃圾桶 · {0} 張截圖";
    CleanupUndoTitle => "Restore the last batch of {0} screenshots?", "恢复上次清理的全部 {0} 张截图？", "還原上次清理的全部 {0} 張截圖？";
    CleanupUndoDetail => "Restore all listed files and their history details. Existing files will never be replaced.", "恢复列表中的全部文件及历史详情，不覆盖已有文件。", "還原清單中的全部檔案及歷史詳細資料，不覆寫現有檔案。";
    CleanupRestore => "Restore Batch", "整批恢复", "整批還原";
    CleanupRestored => "Restored {0} screenshots and their history details", "已恢复 {0} 张截图及其历史详情", "已還原 {0} 張截圖及其歷史詳細資料";
    CleanupNoUndo => "No screenshot cleanup to undo in this session.", "本次运行中没有可撤销的截图清理。", "本次執行期間沒有可復原的截圖清理。";
    CleanupChanged => "History, a file or a destination changed. The batch was left unchanged.", "历史、文件或目标路径已变化，整批未更改。", "歷史、檔案或目標路徑已變更，整批未更改。";
    CleanupRefused => "Trash could not accept a file. No screenshots were moved.", "废纸篓无法接收文件，未移走任何截图。", "垃圾桶無法接收檔案，未移走任何截圖。";
    CleanupSaveFailed => "Couldn’t save history. The batch was rolled back.", "历史保存失败，已回退整批操作。", "歷史儲存失敗，已回復整批操作。";
    CleanupRecovery => "Some files could not be put back automatically. Check Finder Trash and the original folders before retrying.", "部分文件无法自动放回，请检查访达废纸篓和原文件夹后再试。", "部分檔案無法自動放回，請檢查 Finder 垃圾桶和原始檔案夾後再試。";
    HistoryNearNone => "No visually similar screenshots found outside the archive.", "未归档的截图中没有找到相似画面。", "未封存的截圖中找不到相似畫面。";
    HistoryNearScore => "Lowest hash similarity in this group · {0}%\nCheck the images carefully. Similar images can contain different details.", "组内最低哈希相似度为 {0}%。\n画面相似的截图可能有不同细节，请逐张核对。", "組內最低雜湊相似度為 {0}%。\n畫面相似的截圖可能有不同細節，請逐張核對。";
    HistoryNearRule => "Choose a keeper, then check only the screenshots to move to Trash. Favorites and tagged items are protected ({0}).", "先选一张保留，再勾选要移到废纸篓的截图。收藏和带标签的截图受保护（{0} 张）。", "先選一張保留，再勾選要移到垃圾桶的截圖。收藏和有標籤的截圖受到保護（{0} 張）。";
    HistoryNearFavorite => "Favorite first · #{0}", "优先保留收藏 · 第 {0} 张", "優先保留收藏 · 第 {0} 張";
    HistoryNearLargest => "Largest file · #{0}", "保留最大文件 · 第 {0} 张", "保留最大檔案 · 第 {0} 張";
    HistoryNearCheck => "Move #{0} to Trash · {1}", "将第 {0} 张移到废纸篓 · {1}", "將第 {0} 張移到垃圾桶 · {1}";
    HistoryNearUse => "Include Checked", "加入勾选项", "加入勾選項目";
    HistoryNearUndo => "Undo Moves ({0})", "撤销移除（{0} 项）", "復原移除（{0} 項）";
    HistoryNearRecovery => "Undo now to restore complete moves with their history details. You can also use Put Back in the Finder Trash.", "现在撤销可恢复完整移走的截图及其历史详情。也可在访达的废纸篓中选择「放回原处」。", "立即復原可還原完整移走的截圖及其歷史詳細資料。也可在 Finder 的垃圾桶中選擇「放回原處」。";
    HistoryNearRestored => "Restored {0} of {1} screenshots. Check the Trash for any remaining files. Existing files were kept.", "已恢复 {1} 张中的 {0} 张。未覆盖现有文件，请在废纸篓中检查其余文件。", "已還原 {1} 張中的 {0} 張。未覆寫現有檔案，請在垃圾桶中檢查其餘檔案。";
    HistoryDuplicatesHelp => "Review identical and similar screenshots outside the archive.", "检查未归档的相同或相似截图。", "檢查未封存的相同或相似截圖。";
    HistoryDuplicatesNone => "No matching screenshots found", "未找到重复或相似截图", "找不到重複或相似的截圖";
    HistoryDuplicatesEmpty => "Capture History is empty. Save a screenshot before looking for duplicates.", "截图历史为空，请先保存截图再查重。", "截圖歷史為空，請先儲存截圖再尋找重複項目。";
    HistoryDuplicatesNewest => "Keep Newest · #{0}", "保留最新 · 第 {0} 张", "保留最新 · 第 {0} 張";
    HistoryDuplicatesGroup => "Possible duplicates · Group {0} of {1}", "疑似重复截图 · 第 {0} 组，共 {1} 组", "疑似重複截圖 · 第 {0} 組，共 {1} 組";
    HistoryDuplicatesExact => "The PNG files are identical. Editable documents may differ.", "PNG 文件内容相同，可编辑文档可能不同。", "PNG 檔案內容相同，可編輯文件可能不同。";
    HistoryDuplicatesSimilar => "Same dimensions, similar file sizes and OCR text. Check the images for differences.", "截图尺寸相同，文件大小和 OCR 文字相近。请核对画面差异。", "截圖尺寸相同，檔案大小和 OCR 文字相近。請核對畫面差異。";
    HistoryDuplicatesRule => "Choose one to keep. The rest will be listed for removal, except favorites and tagged screenshots ({0} protected).", "选一张保留，其余将列入待移除清单。收藏和带标签的截图始终保留（已保护 {0} 张）。", "選一張保留，其餘將列入待移除清單。收藏和有標籤的截圖一律保留（已保護 {0} 張）。";
    HistoryDuplicatesAllProtected => "Every screenshot in this group is a favorite or has a tag. All will be kept.", "这组截图均已收藏或带有标签，将全部保留。", "這組截圖皆已收藏或有標籤，將全部保留。";
    HistoryDuplicatesProtected => "Protected", "受保护", "受保護";
    HistoryDuplicatesEditable => "Editable", "可编辑", "可編輯";
    HistoryDuplicatesKeep => "Keep", "保留", "保留";
    HistoryDuplicatesUse => "Use Choice", "采用此选择", "採用此選擇";
    HistoryDuplicatesSkip => "Skip Group", "跳过此组", "略過此組";
    HistoryDuplicatesNoTargets => "No screenshots queued for removal", "没有待移除的截图", "沒有待移除的截圖";
    HistoryDuplicatesConfirm => "Move screenshots to the Trash? · {0} selected", "将列出的 {0} 张截图移到废纸篓？", "將列出的 {0} 張截圖移到垃圾桶？";
    HistoryDuplicatesDetail => "Groups selected · {0}\nProtected screenshots kept · {1}\nEditable documents moving with the screenshots · {2}\nYou can restore these files from the Trash.", "将清理 {0} 组，其中 {1} 张受保护的截图会保留。另有 {2} 份可编辑文档将一同移走。可从废纸篓恢复。", "將清理 {0} 組，其中 {1} 張受保護的截圖會保留。另有 {2} 份可編輯文件將一併移走。可從垃圾桶復原。";
    HistoryDuplicatesResult => "{0} moved to Trash · {1} failed or skipped", "已移到废纸篓 {0} 项 · 失败或跳过 {1} 项", "已移到垃圾桶 {0} 項 · 失敗或略過 {1} 項";
    HistoryDuplicatesChanged => "Skipped because a file, details or protection changed — {0}", "文件、标题备注或保护状态已变更，已跳过 — {0}", "檔案、標題備註或保護狀態已變更，已略過 — {0}";
    HistoryDuplicatesFailed => "Couldn’t move to Trash — {0}", "无法移到废纸篓 — {0}", "無法移到垃圾桶 — {0}";
    HistoryDuplicatesPartial => "PNG moved. Couldn’t move the editable document — {0}", "PNG 已移走，可编辑文档未能移走 — {0}", "PNG 已移走，可編輯文件未能移走 — {0}";
    HistoryMoveToTrash => "Move to Trash", "移到废纸篓", "移到垃圾桶";
    HistoryShowMore => "Show More", "显示更多", "顯示更多";
    HistoryDeleteTitle => "Move “{0}” to the Trash?", "将“{0}”移到废纸篓？", "將“{0}”移到垃圾桶？";
    HistoryDeleteDetail => "Its editable document and recording sidecars go with it. You can put them back from the Trash.", "它的可编辑文档和录屏附属文件也会一起移走，可以从废纸篓中放回。", "它的可編輯文檔和錄影附屬檔案也會一起移走，可以從垃圾桶中放回。";
    HistoryBatchDeleteTitle => "Move {0} selected captures to the Trash?", "将选中的 {0} 项移到废纸篓？", "將選中的 {0} 項移到垃圾桶？";
    HistoryBatchDeleteDetail => "Their editable documents and recording sidecars go too. You can put them back from the Trash.", "它们的可编辑文档和录屏附属文件也会一起移走，可以从废纸篓中放回。", "它們的可編輯文檔和錄影附屬檔案也會一起移走，可以從垃圾桶中放回。";
    HistoryRetentionBanner => "Eligible for cleanup (older than {1} days) · {0}", "可清理 {0} 项，均已超过 {1} 天。", "可清理 {0} 項，均已超過 {1} 天。";
    HistoryRetentionButton => "Preview Cleanup…", "预览清理…", "預覽清理…";
    HistoryRetentionConfirmTitle => "Move captures older than {0} days to the Trash?", "将超过 {0} 天的项目移到废纸篓？", "將超過 {0} 天的項目移到垃圾桶？";
    HistoryRetentionConfirmDetail => "{0} items outside the archive selected for cleanup ({1} total), including linked documents and recording files. You can restore them from the Trash.", "将清理未归档的 {0} 项，共 {1}，包括关联文档和录屏附属文件。可以从废纸篓中恢复。", "將清理未封存的 {0} 項，共 {1}，包括關聯文件和錄影附屬檔案。可以從垃圾桶中復原。";
    HistoryKeepAll => "Keep everything", "全部保留", "全部保留";
    HistoryKeep30 => "30 days", "30 天", "30 天";
    HistoryKeep90 => "90 days", "90 天", "90 天";
    HistoryKeep180 => "180 days", "180 天", "180 天";
    HistoryProtectFavorites => "Keep favorites during cleanup", "清理时保留收藏项目", "清理時保留最愛項目";
    HistoryProtectTagged => "Keep tagged captures during cleanup", "清理时保留带标签的项目", "清理時保留有標籤的項目";
    HistoryCleanupChanged => "History changed. Preview cleanup again.", "历史已更改，请重新预览清理。", "歷史已變更，請重新預覽清理。";
    HistoryCleanupUnavailable => "Couldn’t verify all files. No captures were moved.", "无法核对所有文件，未移动任何项目。", "無法核對所有檔案，未移動任何項目。";
    HistoryCleanupSaveFailed => "Couldn’t save the updated history index. Moved files are in the Trash.", "无法保存更新后的历史索引。已移动的文件在废纸篓中。", "無法儲存更新後的歷史索引。已移動的檔案在垃圾桶中。";
    HistoryRetentionLabel => "Keep history:", "历史保留：", "歷史保留：";
    HistoryRetentionNote => "Preview the count and size in Capture History. Nothing moves to the Trash until you confirm.", "在截图历史中预览清理数量和大小。只有确认后才会移到废纸篓。", "在截圖歷史中預覽清理數量和大小。只有確認後才會移到垃圾桶。";
    HistoryTrashFailed => "Couldn’t move to the Trash", "无法移到废纸篓", "無法移到垃圾桶";
    HistoryTrashFailedDetail => "{0} could not be moved. Nothing was deleted.", "无法移动 {0}，没有删除任何文件。", "無法移動 {0}，沒有刪除任何檔案。";
    HistoryTrashPartialDetail => "{0} could not be moved. Items already moved are in the Trash and can be restored.", "无法移动 {0}。已移走的项目在废纸篓中，可以恢复。", "無法移動 {0}。已移走的項目在垃圾桶中，可以恢復。";
    HistoryMissingFile => "That file is no longer there", "该文件已不存在", "該檔案已不存在";
    HistoryCancel => "Cancel", "取消", "取消";

    // -- trim & GIF ---------------------------------------------------------------
    CardTrim => "Trim / GIF…", "剪辑 / GIF…", "剪輯 / GIF…";
    HistoryTrim => "Trim or Export GIF…", "剪辑或导出 GIF…", "剪輯或匯出 GIF…";
    TrimWindowTitle => "Trim Recording", "剪辑录屏", "剪輯錄影";
    TrimStart => "Start:", "开始：", "開始：";
    TrimEnd => "End:", "结束：", "結束：";
    TrimLength => "Length: {0} of {1}", "时长：{0}（共 {1}）", "長度：{0}（共 {1}）";
    TrimSave => "Save Trimmed", "保存剪辑", "儲存剪輯";
    GifWidthLabel => "GIF width:", "GIF 宽度：", "GIF 寬度：";
    GifWidthOriginal => "Original", "原始尺寸", "原始尺寸";
    GifFpsLabel => "Frame rate:", "帧率：", "畫格率：";
    GifFps => "{0} fps", "{0} 帧/秒", "{0} 畫格/秒";
    GifEstimate => "About {0} · {1} frames · {2}", "约 {0} · {1} 帧 · {2}", "約 {0} · {1} 畫格 · {2}";
    GifCapped => "only the first {0} frames", "仅前 {0} 帧", "僅前 {0} 畫格";
    GifExport => "Export GIF…", "导出 GIF…", "匯出 GIF…";
    ClipTrimming => "Trimming…", "正在剪辑…", "正在剪輯…";
    ClipMakingGif => "Making GIF…", "正在生成 GIF…", "正在生成 GIF…";
    ToastTrimDone => "Recording trimmed", "录屏已剪辑", "錄影已剪輯";
    ToastTrimStepsDropped => "{0} — tutorial steps weren’t kept; make them again from the trimmed recording.", "{0} — 教程步骤未保留，请用剪辑后的录屏重新生成。", "{0} — 教學步驟未保留，請用剪輯後的錄影重新生成。";
    ToastTrimFailed => "Couldn’t trim the recording", "无法剪辑录屏", "無法剪輯錄影";
    ToastTrimNothing => "Move Start or End to choose a shorter part first", "请先拖动开始或结束，选择更短的片段", "請先拖動開始或結束，選擇更短的片段";
    ToastGifSaved => "GIF saved", "GIF 已保存", "GIF 已儲存";
    ToastGifFailed => "Couldn’t make the GIF", "无法生成 GIF", "無法生成 GIF";
    ToastClipCancelled => "Export cancelled", "已取消导出", "已取消匯出";
    ToastClipBusy => "Wait for the current export to finish", "请等待当前导出完成", "請等待目前匯出完成";

    // -- sharing ------------------------------------------------------------------
    ShareSection => "Sharing", "分享", "分享";
    ShareLocal => "Copy Local Link…", "拷贝本地链接…", "複製本機連結…";
    ShareManage => "Manage Local Links…", "管理本地链接…", "管理本機連結…";
    ShareLocalDetail => "Create a separate copy of “{0}” on this Mac. Private limits access to your account. Public allows other users with folder access to read the copy. Lumora removes it after the chosen time while running or at next launch. The file link works until removal.", "在这台 Mac 上为“{0}”创建独立副本。私密副本仅限你的账户访问，公开副本可由能访问该文件夹的其他用户读取。Lumora 会在运行期间到期后或下次启动时清理，删除前文件链接仍可用。", "在這台 Mac 上為「{0}」建立獨立副本。私密副本僅限你的帳號存取，公開副本可由能存取該資料夾的其他使用者讀取。Lumora 會在執行期間到期後或下次啟動時清理，刪除前檔案連結仍可用。";
    ShareOneHour => "1 hour", "1 小时", "1 小時";
    ShareRemaining => "{0} min left", "剩余 {0} 分钟", "剩餘 {0} 分鐘";
    ShareExpired => "Expired", "已过期", "已到期";
    ShareManageDetail => "Choose a local copy to copy its link again or revoke access. Revoking deletes only that copy. The original and any copies already saved by others are unaffected.", "选择本地副本，可重新拷贝链接或撤销访问。撤销只删除该副本，不影响原文件和他人已保存的副本。", "選擇本機副本，可重新複製連結或撤銷存取。撤銷只刪除該副本，不影響原始檔和他人已儲存的副本。";
    ShareRevokeTitle => "Revoke the local link for “{0}”?", "撤销“{0}”的本地链接？", "撤銷「{0}」的本機連結？";
    ShareEmpty => "No local links", "暂无本地链接", "尚無本機連結";
    ShareBusy => "A local link operation is in progress", "正在处理本地链接", "正在處理本機連結";
    ShareUnavailable => "Couldn’t access this local copy", "无法访问该本地副本", "無法存取此本機副本";
    ShareCopyFailed => "Copy failed. Try again in Manage Local Links.", "拷贝失败，请在“管理本地链接”中重试。", "複製失敗，請在「管理本機連結」中重試。";
    ShareCopied => "Local link copied", "本地链接已拷贝", "本機連結已複製";
    ShareRevokeFailed => "Couldn’t revoke the local link", "无法撤销本地链接", "無法撤銷本機連結";
    ShareLinkProvider => "Link provider:", "链接服务：", "連結服務：";
    ShareProviderLocal => "Local files", "本地文件", "本機檔案";
    ShareProviderS3 => "Self-hosted S3-compatible", "自托管 S3 兼容存储", "自託管 S3 相容儲存";
    SharePrivacyLabel => "Privacy:", "隐私：", "隱私：";
    SharePrivacyPrivate => "Private link", "私密链接", "私密連結";
    SharePrivacyPublic => "Public link", "公开链接", "公開連結";
    SharePrivacyNote => "Private links use a signed or equivalent access URL. Lumora never changes your bucket ACL.", "私密链接使用签名或同等访问 URL。Lumora 不会修改你的存储桶 ACL。", "私密連結使用簽名或同等存取 URL。Lumora 不會修改你的儲存貯體 ACL。";
    ShareExpirationLabel => "Link expires:", "链接过期：", "連結到期：";
    ShareExpirationDefault => "7 days", "7 天", "7 天";
    ShareExpirationNever => "Never", "永不过期", "永不到期";
    ShareCopyLink => "Copy Link", "拷贝链接", "複製連結";
    ShareRevoke => "Revoke Link", "撤销链接", "撤銷連結";
    ToastShareCreated => "Share link created", "分享链接已创建", "分享連結已建立";
    ToastShareRevoked => "Share link revoked", "分享链接已撤销", "分享連結已撤銷";
    ToastShareFailed => "Couldn’t create a share link", "无法创建分享链接", "無法建立分享連結";
    ShareLocalOnlyNote => "No cloud account is used by the local adapter.", "本地适配器不会使用云账号。", "本機適配器不會使用雲端帳號。";

    TranscriptBurnIn => "Burn In Subtitles…", "烧录字幕…", "燒錄字幕…";
    SubtitleSizeLabel => "Size:", "字号：", "字號：";
    SubtitleSizeSmall => "Small", "小", "小";
    SubtitleSizeMedium => "Medium", "中", "中";
    SubtitleSizeLarge => "Large", "大", "大";
    SubtitlePositionLabel => "Position:", "位置：", "位置：";
    SubtitlePositionBottom => "Bottom", "底部", "底部";
    SubtitlePositionTop => "Top", "顶部", "頂部";
    SubtitleBackgroundBox => "Background box", "背景框", "背景框";
    ClipBurningSubtitles => "Burning in subtitles…", "正在烧录字幕…", "正在燒錄字幕…";
    ToastSubtitlesBurned => "Subtitled recording saved", "已保存带字幕的录屏", "已儲存帶字幕的錄影";
    ToastSubtitlesBurnFailed => "Couldn’t burn in the subtitles", "无法烧录字幕", "無法燒錄字幕";
    ToastSubtitlesNone => "There are no subtitles to burn in", "没有可烧录的字幕", "沒有可燒錄的字幕";
    SubtitlePreviewLoading => "Loading preview…", "正在载入预览…", "正在載入預覽…";
    SubtitlePreviewNoVideo => "This recording has no video, so there is no subtitle preview.", "此录音没有画面，无法预览字幕。", "此錄音沒有畫面，無法預覽字幕。";
    SubtitlePreviewFailed => "Couldn’t load a preview frame", "无法载入预览画面", "無法載入預覽畫面";

    // -- scrolling capture (v0.6) -------------------------------------------------
    ScrollingCapture => "Scrolling Capture", "滚动截图", "滾動截圖";
    HintScroll => "Drag to choose the area to scroll through  ·  Esc to cancel", "拖动选择要滚动截取的区域  ·  按 Esc 取消", "拖動選擇要滾動擷取的區域  ·  按 Esc 取消";
    ScrollPrompt => "Scroll slowly…", "请缓慢滚动…", "請緩慢滾動…";
    ScrollFrames => "{0} frames", "已截取 {0} 帧", "已擷取 {0} 畫格";
    ScrollProgress => "{0} frames · {1} px", "{0} 帧 · {1} 像素", "{0} 畫格 · {1} 像素";
    ScrollProgressOne => "1 frame · {0} px", "1 帧 · {0} 像素", "1 畫格 · {0} 像素";
    ScrollRetrying => "Retrying…", "正在重试…", "正在重試…";
    ScrollPaused => "Scroll to retry", "已暂停，滚动重试", "已暫停，滾動重試";
    ScrollDone => "Done", "完成", "完成";
    ScrollCancel => "Cancel", "取消", "取消";
    ToastScrollCapped => "Scrolling capture reached its height limit", "滚动截图已达到高度上限", "滾動截圖已達到高度上限";
    ToastScrollNoOverlap => "Lost track of the scrolling, so the capture stopped there", "无法衔接滚动内容，截图已在此处停止", "無法銜接滾動內容，截圖已在此處停止";
    ToastScrollNoOverlapDetail => "Scroll a little slower next time.", "下次请滚动得慢一些。", "下次請滾動得慢一些。";
    ToastScrollStopped => "Scrolling capture stopped: the screen could not be captured", "滚动截图已停止：无法截取屏幕", "滾動截圖已停止：無法擷取螢幕";
    ToastScrollPaused => "Scrolling capture paused", "滚动截图已暂停", "滾動截圖已暫停";
    ToastScrollPausedDetail => "Scroll in the selection to retry, or press Done to save.", "在选区内滚动重试，或按“完成”保留截图。", "在選取區內滾動重試，或按「完成」保留截圖。";
    ToastScrollRetryDetail => "Scroll in the selection to retry the first frame.", "在选区内滚动，重新截取第一帧。", "在選取區內滾動，重新擷取第一個畫格。";
    ToastScrollExporting => "Preparing long image…", "正在准备长图…", "正在準備長圖…";
    ErrImageTooLarge => "The image is too large. Try a smaller selection.", "图像过大，请缩小截图范围。", "影像過大，請縮小擷取範圍。";
}

#[cfg(test)]
mod tests {
    use super::*;

    fn placeholders(s: &str) -> Vec<String> {
        let mut v: Vec<String> = Vec::new();
        let b = s.as_bytes();
        let mut i = 0;
        while i < b.len() {
            if b[i] == b'{' {
                if let Some(end) = s[i..].find('}') {
                    v.push(s[i..i + end + 1].to_string());
                    i += end;
                }
            }
            i += 1;
        }
        v.sort();
        v
    }

    #[test]
    fn every_key_has_all_languages() {
        for &m in Msg::ALL {
            for lang in Language::ALL {
                let s = m.text(lang);
                assert!(!s.trim().is_empty(), "{m:?} is empty in {lang:?}");
                assert_eq!(s, s.trim(), "{m:?} has stray whitespace in {lang:?}");
            }
        }
        assert!(Msg::ALL.len() > 100);
    }

    #[test]
    fn history_abc_dynamic_labels_use_every_argument_once() {
        // The three translations could all lose the same argument. Check
        // against the calling dialogs as well as against one another.
        for (key, count) in [
            (Msg::InboxTitle, 2),
            (Msg::InboxProgress, 3),
            (Msg::InboxSaved, 1),
            (Msg::MetadataImage, 3),
            (Msg::MetadataApp, 1),
            (Msg::MetadataWindow, 1),
            (Msg::MetadataTime, 1),
            (Msg::MetadataCounts, 4),
            (Msg::MetadataResolution, 2),
            (Msg::MetadataRatio, 2),
            (Msg::MetadataStripPreview, 1),
            (Msg::MetadataKeepPreview, 1),
            (Msg::AuditTotals, 2),
            (Msg::AuditGroups, 2),
            (Msg::AuditVolume, 3),
            (Msg::AuditPage, 3),
            (Msg::AuditKeep, 1),
            (Msg::AuditLink, 1),
            (Msg::AuditProgress, 3),
            (Msg::ProjectPinned, 1),
            (Msg::ProjectArchived, 1),
            (Msg::ProjectChecked, 1),
            (Msg::ProjectSummary, 2),
            (Msg::ProjectDeleteTitle, 1),
            (Msg::WorkbenchTitle, 1),
            (Msg::WorkbenchHelp, 1),
            (Msg::WorkbenchCopyItem, 1),
            (Msg::WorkbenchCopied, 1),
            (Msg::CleanupScores, 2),
            (Msg::CleanupVisual, 1),
            (Msg::CleanupSharpest, 1),
            (Msg::CleanupRule, 1),
            (Msg::CleanupMoved, 1),
            (Msg::CleanupUndoTitle, 1),
            (Msg::CleanupRestored, 1),
            (Msg::TemplateConflict, 1),
            (Msg::HistoryHitCount, 2),
            (Msg::TagRulesHelp, 2),
            (Msg::TagRulesFields, 2),
            (Msg::TagRulesRange, 3),
            (Msg::TagRulesNew, 1),
            (Msg::TagRulesConfirm, 1),
            (Msg::TagRulesUndoConfirm, 1),
            (Msg::TimelinePair, 2),
            (Msg::TimelineEarlier, 1),
            (Msg::TimelineLater, 1),
            (Msg::TimelineSummary, 2),
            (Msg::HistoryBatchRange, 3),
            (Msg::HistoryBatchBefore, 1),
            (Msg::HistoryBatchAfter, 1),
            (Msg::HistoryBatchUndoSummary, 2),
            (Msg::ReviewPosition, 2),
            (Msg::ReviewCount, 2),
            (Msg::LayersRange, 3),
            (Msg::GridValue, 1),
            (Msg::GridHelp, 1),
            (Msg::LayersRenameHelp, 1),
            (Msg::LayersInvalid, 1),
            (Msg::LayersConfirm, 1),
            (Msg::LayersVersion, 2),
            (Msg::HistoryPalettePoint, 2),
            (Msg::HistoryPaletteCopied, 1),
            (Msg::HistoryPaletteRatio, 3),
            (Msg::HistoryPaletteConfirm, 1),
            (Msg::HistoryPaletteNewHelp, 1),
            (Msg::HistoryPaletteNameInvalid, 1),
            (Msg::HistoryPaletteLimit, 1),
            (Msg::HistoryPaletteColorLimit, 1),
            (Msg::WatermarkSelect, 1),
            (Msg::WatermarkInvalidText, 1),
            (Msg::WatermarkInvalid, 1),
            (Msg::WatermarkReview, 2),
            (Msg::WatermarkReady, 2),
            (Msg::WatermarkFailed, 1),
            (Msg::WatermarkSaved, 1),
            (Msg::WatermarkReport, 2),
            (Msg::HistoryCollageInvalidTitle, 2),
            (Msg::HistoryCollagePreview, 2),
            (Msg::HistoryLongSelect, 1),
            (Msg::HistoryMaskSelect, 1),
            (Msg::HistoryMaskReview, 2),
            (Msg::HistoryMaskAreaInvalid, 1),
            (Msg::HistoryMaskRegions, 1),
            (Msg::HistoryMaskPreview, 3),
            (Msg::HistoryTranslateTitle, 1),
            (Msg::HistoryTranslatePage, 3),
            (Msg::HistoryTranslateCopyRow, 1),
            (Msg::HistoryTranslateCopiedRow, 1),
            (Msg::HistoryTranslateInvalid, 2),
            (Msg::HistoryTranslateDuplicate, 1),
            (Msg::HistoryTranslateFull, 1),
            (Msg::HistoryLongInvalid, 1),
            (Msg::HistoryLongSuggestion, 1),
            (Msg::TemplateNoSpace, 1),
            (Msg::TemplateSkipOnly, 1),
            (Msg::TemplateImported, 2),
            (Msg::HistoryStatsTotals, 3),
            (Msg::HistoryStatsScreenshots, 1),
            (Msg::HistoryStatsCoverage, 3),
            (Msg::HistoryStatsTags, 1),
            (Msg::HistoryNotesCounts, 3),
            (Msg::HistoryNotesGroup, 2),
            (Msg::HistoryNotesSummary, 4),
        ] {
            let expected: Vec<_> = (0..count).map(|i| format!("{{{i}}}")).collect();
            for lang in Language::ALL {
                assert_eq!(placeholders(key.text(lang)), expected, "{key:?} {lang:?}");
            }
        }
        for lang in Language::ALL {
            let coverage = format_args_into(Msg::HistoryStatsCoverage.text(lang), &[&"66.7", &2, &3]);
            assert!(coverage.contains("66.7%") && coverage.contains("2/3"));
            let conflict = format_args_into(Msg::TemplateConflict.text(lang), &[&"Style {1}"]);
            assert!(conflict.contains("Style {1}"));
        }
    }

    #[test]
    fn history_review_arguments_match_the_queue() {
        for lang in Language::ALL {
            assert_eq!(placeholders(Msg::HistoryReviewProgress.text(lang)), ["{0}", "{1}", "{2}"]);
            assert_eq!(placeholders(Msg::HistoryReviewScore.text(lang)), ["{0}"]);
            assert_eq!(placeholders(Msg::HistoryReviewSummary.text(lang)), ["{0}", "{1}", "{2}", "{3}"]);
        }
    }

    #[test]
    fn history_ocr_replace_arguments_match_the_preview() {
        for lang in Language::ALL {
            for key in [Msg::HistoryOcrReplaceSummary, Msg::HistoryOcrReplaceRow] {
                assert_eq!(placeholders(key.text(lang)), ["{0}", "{1}", "{2}"]);
            }
            assert_eq!(placeholders(Msg::HistoryOcrReplaceUndoReview.text(lang)), ["{0}"]);
        }
    }

    #[test]
    fn near_duplicate_labels_match_review_arguments() {
        for lang in Language::ALL {
            for key in [
                Msg::HistoryNearScore,
                Msg::HistoryNearRule,
                Msg::HistoryNearFavorite,
                Msg::HistoryNearLargest,
                Msg::HistoryNearUndo,
            ] {
                assert_eq!(placeholders(key.text(lang)), ["{0}"]);
            }
            for key in [Msg::HistoryNearCheck, Msg::HistoryNearRestored] {
                assert_eq!(placeholders(key.text(lang)), ["{0}", "{1}"]);
            }
        }
    }

    #[test]
    fn table_dialog_arguments_match_the_grid() {
        for lang in Language::ALL {
            assert_eq!(placeholders(Msg::HistoryTableSummary.text(lang)), ["{0}", "{1}", "{2}"]);
            assert_eq!(placeholders(Msg::HistoryTableCell.text(lang)), ["{0}", "{1}"]);
            assert!(Msg::HistoryTableLarge.text(lang).contains("1,024"));
        }
    }

    #[test]
    fn calendar_and_entity_dialog_arguments_and_weekdays_match_the_controls() {
        for lang in Language::ALL {
            for key in [Msg::HistoryCalendarCount, Msg::HistoryEntitiesSummary, Msg::HistoryEntitiesRow] {
                assert_eq!(placeholders(key.text(lang)), ["{0}", "{1}"], "{key:?} {lang:?}");
            }
            for key in [Msg::HistoryCalendarSelected, Msg::HistoryCalendarSkipped] {
                assert_eq!(placeholders(key.text(lang)), ["{0}"], "{key:?} {lang:?}");
            }
            let week = Msg::HistoryCalendarWeekdays.text(lang);
            assert_eq!(week, if lang == Language::En { "Mon Tue Wed Thu Fri Sat Sun" } else { "一 二 三 四 五 六 日" });
            for key in [Msg::HistoryCalendar, Msg::HistoryEntities, Msg::HistoryEntitiesCopy, Msg::HistoryEntitiesNotes]
            {
                if lang != Language::En {
                    assert_ne!(key.text(lang), key.text(Language::En));
                }
            }
        }
    }

    #[test]
    fn smart_album_labels_use_each_argument_once() {
        for lang in Language::ALL {
            assert_eq!(placeholders(Msg::HistoryAlbumRow.text(lang)), ["{0}", "{1}", "{2}"]);
            for key in [Msg::HistoryAlbumConfirm, Msg::HistoryAlbumPreview] {
                assert_eq!(placeholders(key.text(lang)), ["{0}"]);
            }
        }
    }

    #[test]
    fn ocr_rename_and_integrity_dialog_arguments_match_their_callers() {
        for lang in Language::ALL {
            for (key, count) in [
                (Msg::OcrRulesInvalid, 2),
                (Msg::OcrRulesDuplicate, 2),
                (Msg::OcrRulesFull, 1),
                (Msg::OcrRulesCounts, 3),
                (Msg::HistoryRenamePreview, 3),
                (Msg::HistoryRenameUndoReview, 1),
                (Msg::HistoryIntegritySummary, 6),
                (Msg::HistoryIntegritySafe, 1),
                (Msg::HistoryIntegrityDangerous, 1),
                (Msg::HistoryIntegrityConfirm, 1),
            ] {
                let expected: Vec<_> = (0..count).map(|i| format!("{{{i}}}")).collect();
                assert_eq!(placeholders(key.text(lang)), expected, "{key:?} {lang:?}");
            }
            for key in [Msg::HistoryRenameTemplateHelp, Msg::HistoryRenameExample, Msg::HistoryRenameInvalid] {
                assert_eq!(placeholders(key.text(lang)), ["{date}", "{seq}", "{tag}"], "{key:?} {lang:?}");
            }
        }
    }

    #[test]
    fn placeholders_match_across_languages() {
        for &m in Msg::ALL {
            let en = placeholders(m.text(Language::En));
            assert_eq!(en, placeholders(m.text(Language::ZhHans)), "{m:?} vs zh-Hans");
            assert_eq!(en, placeholders(m.text(Language::ZhHant)), "{m:?} vs zh-Hant");
        }
    }

    #[test]
    fn ellipses_and_shortcut_glyphs_are_consistent() {
        for &m in Msg::ALL {
            let en = m.text(Language::En);
            for (lang, localized) in
                [(Language::ZhHans, m.text(Language::ZhHans)), (Language::ZhHant, m.text(Language::ZhHant))]
            {
                assert_eq!(en.ends_with('…'), localized.ends_with('…'), "{m:?} {lang:?} ellipsis");
                for glyph in ['⌘', '⇧', '⌥', '⌃', '⌫', '↩'] {
                    assert_eq!(en.contains(glyph), localized.contains(glyph), "{m:?} {lang:?} glyph {glyph}");
                }
            }
        }
    }

    #[test]
    fn chinese_is_actually_translated() {
        // Everything except proper nouns, numbers and codec names differs.
        let same_hans: Vec<Msg> =
            Msg::ALL.iter().copied().filter(|m| m.text(Language::En) == m.text(Language::ZhHans)).collect();
        let same_hant: Vec<Msg> =
            Msg::ALL.iter().copied().filter(|m| m.text(Language::En) == m.text(Language::ZhHant)).collect();
        assert_eq!(same_hans, vec![Msg::AppName]);
        assert_eq!(same_hant, vec![Msg::AppName]);
    }

    #[test]
    fn language_resolution() {
        assert_eq!(LanguagePref::default().resolve(&["zh-Hans", "zh-Hant"]), Language::En);
        assert_eq!(Language::from_tag("zh-Hans-CN"), Some(Language::ZhHans));
        assert_eq!(Language::from_tag("zh-CN"), Some(Language::ZhHans));
        assert_eq!(Language::from_tag("zh_TW"), Some(Language::ZhHant));
        assert_eq!(Language::from_tag("zh-Hant"), Some(Language::ZhHant));
        assert_eq!(Language::from_tag("zh-HK"), Some(Language::ZhHant));
        assert_eq!(Language::from_tag("en-GB"), Some(Language::En));
        assert_eq!(Language::from_tag("ja-JP"), None);
        assert_eq!(Language::from_preferred(&["ja-JP", "zh-Hans", "en"]), Language::ZhHans);
        assert_eq!(Language::from_preferred(&["ja-JP", "zh-TW", "en"]), Language::ZhHant);
        assert_eq!(Language::from_preferred(&["fr-FR"]), Language::En);
        assert_eq!(Language::from_preferred::<&str>(&[]), Language::En);
        assert_eq!(LanguagePref::English.resolve(&["zh-Hans"]), Language::En);
        assert_eq!(LanguagePref::SimplifiedChinese.resolve(&["en"]), Language::ZhHans);
        assert_eq!(LanguagePref::TraditionalChinese.resolve(&["en"]), Language::ZhHant);
        assert_eq!(LanguagePref::System.resolve(&["zh-Hant-HK"]), Language::ZhHant);
    }

    #[test]
    fn pref_serde_uses_tags() {
        #[derive(Serialize, Deserialize, PartialEq, Debug)]
        struct W {
            l: LanguagePref,
        }
        let s = toml::to_string(&W { l: LanguagePref::SimplifiedChinese }).unwrap();
        assert_eq!(s.trim(), "l = \"zh-Hans\"");
        let hant = toml::to_string(&W { l: LanguagePref::TraditionalChinese }).unwrap();
        assert_eq!(hant.trim(), "l = \"zh-Hant\"");
        assert_eq!(toml::from_str::<W>("l = \"system\"").unwrap().l, LanguagePref::System);
        assert_eq!(LanguagePref::English.label(), "English");
        assert_eq!(LanguagePref::TraditionalChinese.label(), "繁體中文");
        assert_eq!(LanguagePref::default(), LanguagePref::English);
    }

    #[test]
    fn formatting_replaces_numbered_placeholders() {
        let s = format_args_into("“{0}” and “{1}”", &[&"A", &2]);
        assert_eq!(s, "“A” and “2”");
        assert_eq!(Msg::CopiedHex.text(Language::ZhHans), "已复制 {0}");
        assert_eq!(Msg::CopiedHex.text(Language::ZhHant), "已複製 {0}");
    }

    #[test]
    fn template_usage_ranges_include_counts_and_a_distinct_empty_state_in_all_languages() {
        let ranges =
            [Msg::TemplateUsageAll, Msg::TemplateUsageToday, Msg::TemplateUsageLast7Days, Msg::TemplateUsageEarlier];
        for (lang, labels) in [
            (Language::En, ["All (3)", "Today (3)", "Last 7 days (3)", "Earlier (3)"]),
            (Language::ZhHans, ["全部（3）", "今天（3）", "最近 7 天（3）", "更早（3）"]),
            (Language::ZhHant, ["全部（3）", "今天（3）", "最近 7 天（3）", "更早（3）"]),
        ] {
            for (msg, expected) in ranges.into_iter().zip(labels) {
                assert_eq!(format_args_into(msg.text(lang), &[&3]), expected);
            }
            for other in
                [Msg::TemplateEmpty, Msg::TemplateNoMatches, Msg::TemplateNoPinnedMatches, Msg::TemplateNoToolMatches]
            {
                assert_ne!(Msg::TemplateNoUsageMatches.text(lang), other.text(lang));
            }
        }
    }

    #[test]
    fn pinned_only_filter_and_empty_state_are_localized() {
        for (lang, label, empty) in [
            (Language::En, "Pinned Only", "No matching pinned templates"),
            (Language::ZhHans, "仅看置顶", "没有匹配的置顶模板"),
            (Language::ZhHant, "僅看置頂", "沒有符合的置頂範本"),
        ] {
            assert_eq!(Msg::TemplatePinnedOnly.text(lang), label);
            assert_eq!(Msg::TemplateNoPinnedMatches.text(lang), empty);
            assert!(Msg::TemplateClearFiltersHelp.text(lang).contains(label));
            assert_ne!(Msg::TemplatePinnedOnlyHelp.text(lang), Msg::TemplateClearFiltersHelp.text(lang));
        }
    }

    #[test]
    fn clear_filters_is_distinct_from_the_single_filter_controls() {
        for (lang, expected) in
            [(Language::En, "Clear Filters"), (Language::ZhHans, "清除筛选"), (Language::ZhHant, "清除篩選")]
        {
            assert_eq!(Msg::TemplateClearFilters.text(lang), expected);
            assert_ne!(Msg::TemplateClearSearch.text(lang), expected);
            assert_ne!(Msg::TemplateShowAllTools.text(lang), expected);
            assert_ne!(Msg::TemplateClearFiltersHelp.text(lang), Msg::TemplateClearSearchHelp.text(lang));
        }
    }

    #[test]
    fn duplicate_template_names_and_feedback_are_localized() {
        for (lang, title, personal) in [
            (Language::En, "Duplicate “Ink {0}”", "Personal Templates"),
            (Language::ZhHans, "复制一份「Ink {0}」", "个人模板"),
            (Language::ZhHant, "複製一份「Ink {0}」", "個人範本"),
        ] {
            assert_eq!(format_args_into(Msg::TemplateDuplicate.text(lang), &[&"Ink {0}"]), title);
            assert!(Msg::TemplateMenuStaleHint.text(lang).contains(personal));
            assert_ne!(Msg::TemplateDuplicateHelp.text(lang), Msg::TemplateLimitHint.text(lang));
            assert_ne!(Msg::TemplateMenuStale.text(lang), Msg::TemplateStoreFailed.text(lang));
        }
    }

    #[test]
    fn template_transfer_feedback_distinguishes_invalid_rows_from_the_limit() {
        for (lang, title, detail) in [
            (Language::En, "Imported 2 templates, skipped 4", "1 invalid · 3 over the limit of 8"),
            (Language::ZhHans, "已导入 2 个模板，跳过 4 个", "无效 1 个 · 超出 8 个上限的有 3 个"),
            (Language::ZhHant, "已匯入 2 個範本，略過 4 個", "無效 1 個 · 超過 8 個上限的有 3 個"),
        ] {
            assert_eq!(format_args_into(Msg::TemplateImported.text(lang), &[&2, &4]), title);
            assert_eq!(format_args_into(Msg::TemplateImportSkipped.text(lang), &[&1, &3, &8]), detail);
            for key in [Msg::TemplateExportHelp, Msg::TemplateImportHelp, Msg::TemplateImportFailedHint] {
                assert!(key.text(lang).contains("JSON"));
            }
        }
    }

    #[test]
    fn template_result_count_shows_matches_before_the_library_total() {
        for (lang, expected) in [
            (Language::En, "Showing 3 of 8"),
            (Language::ZhHans, "显示 3 个，共 8 个"),
            (Language::ZhHant, "顯示 3 個，共 8 個"),
        ] {
            assert_eq!(format_args_into(Msg::TemplateResultCount.text(lang), &[&3, &8]), expected);
        }
    }

    #[test]
    fn template_default_and_empty_library_labels_are_distinct_in_all_languages() {
        for (lang, label, hint) in [
            (Language::En, "Default", "The current default is “Ink {0}”."),
            (Language::ZhHans, "默认", "当前默认模板是「Ink {0}」。"),
            (Language::ZhHant, "預設", "目前的預設範本是「Ink {0}」。"),
        ] {
            assert_eq!(Msg::TemplateDefault.text(lang), label);
            assert_eq!(format_args_into(Msg::TemplateCurrentDefault.text(lang), &[&"Ink {0}"]), hint);
            assert_ne!(Msg::TemplateEmpty.text(lang), Msg::TemplateNoMatches.text(lang));
            assert_ne!(Msg::TemplateSetDefault.text(lang), Msg::TemplateClearDefault.text(lang));
            assert_ne!(Msg::TemplateDefaultSet.text(lang), Msg::TemplateDefaultCleared.text(lang));
        }
    }

    #[test]
    fn global_language_switches() {
        // Single test touches the global to avoid cross-test races.
        set_language(Language::ZhHans);
        assert_eq!(language(), Language::ZhHans);
        assert_eq!(tr(Msg::Copy), "拷贝");
        assert_eq!(trf(Msg::CopiedHex, &[&"#FFFFFF"]), "已复制 #FFFFFF");
        set_language(Language::ZhHant);
        assert_eq!(language(), Language::ZhHant);
        assert_eq!(tr(Msg::Copy), "複製");
        assert_eq!(trf(Msg::CopiedHex, &[&"#FFFFFF"]), "已複製 #FFFFFF");
        set_language(Language::En);
        assert_eq!(tr(Msg::Copy), "Copy");
    }
}
