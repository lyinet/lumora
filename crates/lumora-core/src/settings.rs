//! User settings, persisted as TOML in
//! `~/Library/Application Support/Lumora/settings.toml`.
//!
//! Every field has a serde default, so files written by older (or newer)
//! versions load cleanly: unknown keys are ignored and missing keys fall back
//! to defaults. Values are validated/clamped after loading so a hand-edited
//! file can never put the app into a broken state.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::action::Action;
use crate::ai::AiSettings;
use crate::beautify::BeautifyStyle;
use crate::hotkey::Hotkey;
use crate::i18n::LanguagePref;
use crate::redact::RedactSettings;
use crate::transcript::burn::{SubtitlePosition, SubtitleSize, SubtitleStyle};

/// Errors from loading or saving settings.
#[derive(Debug, Error)]
pub enum SettingsError {
    #[error("could not read or write settings: {0}")]
    Io(#[from] std::io::Error),
    #[error("settings file is not valid TOML: {0}")]
    Parse(#[from] toml::de::Error),
    #[error("could not serialise settings: {0}")]
    Serialize(#[from] toml::ser::Error),
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub general: General,
    pub shortcuts: Shortcuts,
    pub capture: Capture,
    pub recording: Recording,
    /// Last-used beautify style ("remember last"). Missing in pre-v0.3 files.
    pub beautify: BeautifyStyle,
    /// AI writing (v0.4). The API key is in the Keychain, never here.
    pub ai: AiSettings,
    /// Smart redaction (v0.5). Missing in older files.
    pub redact: RedactSettings,
    /// Subtitles / transcription (v0.5). Missing in older files.
    pub transcribe: Transcribe,
    /// Capture history (v0.6). Missing in older files.
    pub history: crate::history::HistorySettings,
    /// Explicitly saved searches, independent of the cleanup policy.
    pub history_filters: crate::history::SavedHistoryFilters,
}

/// Which recogniser turns a recording's speech into text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TranscribeEngine {
    /// Apple Speech on this Mac (no upload).
    #[default]
    OnDevice,
    /// The AI provider's OpenAI-compatible `/audio/transcriptions`.
    Cloud,
}

/// Spoken language of recordings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum TranscribeLanguage {
    /// The app's UI language.
    #[default]
    #[serde(rename = "auto")]
    Auto,
    #[serde(rename = "zh-CN")]
    ZhCn,
    #[serde(rename = "en-US")]
    EnUs,
}

impl TranscribeLanguage {
    /// Resolved locale (`zh-CN`, `zh-TW` or `en-US`); `Auto` follows `ui`.
    pub fn locale(self, ui: crate::i18n::Language) -> &'static str {
        match self {
            Self::ZhCn => "zh-CN",
            Self::EnUs => "en-US",
            Self::Auto => match ui {
                crate::i18n::Language::ZhHans => "zh-CN",
                crate::i18n::Language::ZhHant => "zh-TW",
                crate::i18n::Language::En => "en-US",
            },
        }
    }

    /// ISO-639-1 hint for cloud engines (`zh` / `en`).
    pub fn iso639(self, ui: crate::i18n::Language) -> &'static str {
        if self.locale(ui).starts_with("zh") {
            "zh"
        } else {
            "en"
        }
    }
}

/// Which audio of a recording to transcribe.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TranscribeAudio {
    Mic,
    System,
    #[default]
    Mixed,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Transcribe {
    pub engine: TranscribeEngine,
    pub language: TranscribeLanguage,
    pub audio_source: TranscribeAudio,
    /// Model for the cloud engine.
    pub cloud_model: String,
    /// On-device engine: refuse (instead of using Apple's servers) when the
    /// recogniser can't run locally for the language.
    pub strict_on_device: bool,
    /// Burned-in subtitle text size (v0.6).
    pub subtitle_size: SubtitleSize,
    /// Burned-in subtitles at the bottom or top (v0.6).
    pub subtitle_position: SubtitlePosition,
    /// Burned-in subtitles get a semi-black box behind them (v0.6).
    pub subtitle_box: bool,
}

/// Default cloud transcription model.
pub const DEFAULT_CLOUD_MODEL: &str = "whisper-1";

impl Default for Transcribe {
    fn default() -> Self {
        Transcribe {
            engine: TranscribeEngine::OnDevice,
            language: TranscribeLanguage::Auto,
            audio_source: TranscribeAudio::Mixed,
            cloud_model: DEFAULT_CLOUD_MODEL.to_string(),
            strict_on_device: true,
            subtitle_size: SubtitleSize::Medium,
            subtitle_position: SubtitlePosition::Bottom,
            subtitle_box: true,
        }
    }
}

impl Transcribe {
    /// The burn-in style these settings describe.
    pub fn subtitle_style(&self) -> SubtitleStyle {
        SubtitleStyle { size: self.subtitle_size, position: self.subtitle_position, background: self.subtitle_box }
    }

    /// Remember `style` for the next burn-in.
    pub fn set_subtitle_style(&mut self, style: SubtitleStyle) {
        self.subtitle_size = style.size;
        self.subtitle_position = style.position;
        self.subtitle_box = style.background;
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct General {
    /// Where captures are saved. `None` means `~/Desktop`.
    pub save_folder: Option<PathBuf>,
    /// Filename template; see [`crate::filename`].
    pub filename_template: String,
    pub copy_to_clipboard: bool,
    pub save_to_disk: bool,
    /// Also write an editable `.lumora` document (original capture +
    /// annotations + beautify) next to each saved screenshot. Ignored when
    /// `save_to_disk` is off. Missing in pre-v0.3 files (defaults on).
    pub save_editable_document: bool,
    pub show_quick_access: bool,
    /// Open the annotation editor right after every screenshot.
    pub open_editor_after_capture: bool,
    /// Seconds before an un-hovered Quick Access card dismisses itself.
    pub quick_access_timeout: f64,
    pub play_sounds: bool,
    pub launch_at_login: bool,
    /// UI language; `system` follows macOS's preferred languages.
    pub language: LanguagePref,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Shortcuts {
    #[serde(with = "shortcut_slot")]
    pub capture_area: Option<Hotkey>,
    #[serde(with = "shortcut_slot")]
    pub capture_fullscreen: Option<Hotkey>,
    #[serde(with = "shortcut_slot")]
    pub capture_window: Option<Hotkey>,
    #[serde(with = "shortcut_slot")]
    pub capture_text: Option<Hotkey>,
    #[serde(with = "shortcut_slot")]
    pub record_screen: Option<Hotkey>,
    #[serde(with = "shortcut_slot")]
    pub open_folder: Option<Hotkey>,
    /// Capture history window (v0.6). Missing in older files → ⌥⇧H.
    #[serde(with = "shortcut_slot")]
    pub history: Option<Hotkey>,
    /// Scrolling capture (v0.6). Missing in older files → ⌥⇧S.
    #[serde(with = "shortcut_slot")]
    pub scrolling_capture: Option<Hotkey>,
}

/// A cleared shortcut is written as `""`, so it stays cleared: an omitted
/// key would come back as the default on the next launch.
mod shortcut_slot {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    use crate::hotkey::Hotkey;

    pub fn serialize<S: Serializer>(v: &Option<Hotkey>, s: S) -> Result<S::Ok, S::Error> {
        match v {
            Some(h) => h.serialize(s),
            None => s.serialize_str(""),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Hotkey>, D::Error> {
        let s = String::deserialize(d)?;
        if s.trim().is_empty() {
            return Ok(None);
        }
        s.parse().map(Some).map_err(serde::de::Error::custom)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Capture {
    pub show_magnifier: bool,
    pub show_crosshair: bool,
    /// Include the window's drop shadow in window captures.
    pub window_shadow: bool,
    /// Hover-to-pick windows in the area overlay.
    pub window_picking: bool,
    /// Save at the display's native (Retina) scale rather than 1×.
    pub retina: bool,
    /// Show the floating actions panel after Capture Text copies the text.
    /// Missing in pre-v0.5 files (defaults on).
    pub text_actions_panel: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Codec {
    H264,
    Hevc,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Recording {
    /// Frames per second: 30 or 60.
    pub fps: u32,
    pub codec: Codec,
    pub show_cursor: bool,
    pub system_audio: bool,
    pub microphone: bool,
    /// `AVCaptureDevice.uniqueID` of the microphone; `None` = system default.
    pub microphone_device: Option<String>,
    /// Draw a ripple at every click while recording (visible in the video).
    pub show_clicks: bool,
    /// Show a keystroke HUD (shortcuts and special keys) in the video.
    /// Missing in pre-v0.6 files (defaults off).
    pub keystroke_hud: bool,
    /// Where the keystroke HUD sits inside the recorded area.
    pub keystroke_hud_position: crate::keystroke::HudPosition,
    /// Countdown before recording starts; 0 disables it.
    pub countdown: u32,
    /// Target video bitrate in Mbit/s at 1080p; scaled by pixel count.
    pub quality_mbps: f64,
}

impl Default for General {
    fn default() -> Self {
        General {
            save_folder: None,
            filename_template: crate::filename::DEFAULT_TEMPLATE.to_string(),
            copy_to_clipboard: true,
            save_to_disk: true,
            save_editable_document: true,
            show_quick_access: true,
            open_editor_after_capture: false,
            quick_access_timeout: 6.0,
            play_sounds: true,
            launch_at_login: false,
            // New installs start in English. An explicit value in an older
            // settings file still deserialises and remains the user's choice.
            language: LanguagePref::English,
        }
    }
}

impl Default for Shortcuts {
    fn default() -> Self {
        let d = |a: Action| a.default_shortcut().parse().ok();
        Shortcuts {
            capture_area: d(Action::CaptureArea),
            capture_fullscreen: d(Action::CaptureFullscreen),
            capture_window: d(Action::CaptureWindow),
            capture_text: d(Action::CaptureText),
            record_screen: d(Action::RecordScreen),
            open_folder: d(Action::OpenFolder),
            history: d(Action::History),
            scrolling_capture: d(Action::ScrollingCapture),
        }
    }
}

impl Shortcuts {
    pub fn get(&self, a: Action) -> Option<Hotkey> {
        match a {
            Action::CaptureArea => self.capture_area,
            Action::CaptureFullscreen => self.capture_fullscreen,
            Action::CaptureWindow => self.capture_window,
            Action::CaptureText => self.capture_text,
            Action::RecordScreen => self.record_screen,
            Action::OpenFolder => self.open_folder,
            Action::History => self.history,
            Action::ScrollingCapture => self.scrolling_capture,
        }
    }

    pub fn set(&mut self, a: Action, h: Option<Hotkey>) {
        let slot = match a {
            Action::CaptureArea => &mut self.capture_area,
            Action::CaptureFullscreen => &mut self.capture_fullscreen,
            Action::CaptureWindow => &mut self.capture_window,
            Action::CaptureText => &mut self.capture_text,
            Action::RecordScreen => &mut self.record_screen,
            Action::OpenFolder => &mut self.open_folder,
            Action::History => &mut self.history,
            Action::ScrollingCapture => &mut self.scrolling_capture,
        };
        *slot = h;
    }

    /// All `(action, hotkey)` pairs that are bound.
    pub fn bound(&self) -> Vec<(Action, Hotkey)> {
        Action::ALL.iter().filter_map(|&a| self.get(a).map(|h| (a, h))).collect()
    }

    /// The main shortcuts in one line for the "running in the menu bar"
    /// launch toast, e.g. `⌥⇧4 Capture Area · ⌥⇧R Record Screen · …`, in the
    /// current language. `None` when none of them is bound.
    pub fn launch_summary(&self) -> Option<String> {
        let parts: Vec<String> = [Action::CaptureArea, Action::RecordScreen, Action::History]
            .iter()
            .filter_map(|&a| self.get(a).map(|h| format!("{h} {}", a.title())))
            .collect();
        (!parts.is_empty()).then(|| parts.join("  ·  "))
    }
}

impl Default for Capture {
    fn default() -> Self {
        Capture {
            show_magnifier: true,
            show_crosshair: true,
            window_shadow: true,
            window_picking: true,
            retina: true,
            text_actions_panel: true,
        }
    }
}

impl Default for Recording {
    fn default() -> Self {
        Recording {
            fps: 60,
            codec: Codec::H264,
            show_cursor: true,
            system_audio: false,
            microphone: false,
            microphone_device: None,
            show_clicks: true,
            keystroke_hud: false,
            keystroke_hud_position: crate::keystroke::HudPosition::BottomCenter,
            countdown: 3,
            quality_mbps: 12.0,
        }
    }
}

impl Settings {
    /// `~/Library/Application Support/Lumora/settings.toml`, derived from
    /// `$HOME`. Returns `None` if `$HOME` is unset.
    pub fn default_path() -> Option<PathBuf> {
        std::env::var_os("HOME").map(|h| Self::path_in_home(Path::new(&h)))
    }

    /// The settings path for a given home directory.
    pub fn path_in_home(home: &Path) -> PathBuf {
        home.join("Library/Application Support/Lumora/settings.toml")
    }

    /// Parse from TOML and validate.
    pub fn from_toml(s: &str) -> Result<Settings, SettingsError> {
        let mut settings: Settings = toml::from_str(s)?;
        settings.validate();
        Ok(settings)
    }

    pub fn to_toml(&self) -> Result<String, SettingsError> {
        Ok(toml::to_string_pretty(self)?)
    }

    /// Load from `path`. A missing file yields defaults; a corrupt file is an
    /// error (the caller should back it up and fall back to defaults).
    pub fn load(path: &Path) -> Result<Settings, SettingsError> {
        match std::fs::read_to_string(path) {
            Ok(s) => Self::from_toml(&s),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Settings::default()),
            Err(e) => Err(e.into()),
        }
    }

    /// Load, falling back to defaults on any error. A corrupt file is moved
    /// aside to `settings.toml.bak` so the user's data is not lost.
    pub fn load_or_default(path: &Path) -> Settings {
        match Self::load(path) {
            Ok(s) => s,
            Err(SettingsError::Parse(_)) => {
                let _ = std::fs::rename(path, path.with_extension("toml.bak"));
                Settings::default()
            }
            Err(_) => Settings::default(),
        }
    }

    /// Atomically write to `path` (write temp file, then rename), creating
    /// the parent directory if needed.
    pub fn save(&self, path: &Path) -> Result<(), SettingsError> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("toml.tmp");
        std::fs::write(&tmp, self.to_toml()?)?;
        std::fs::rename(&tmp, path)?;
        Ok(())
    }

    /// Publish a library edit only after the atomic settings write succeeds.
    pub fn save_history_filters(
        &mut self,
        path: &Path,
        filters: crate::history::SavedHistoryFilters,
    ) -> Result<(), SettingsError> {
        let previous = std::mem::replace(&mut self.history_filters, filters);
        if let Err(error) = self.save(path) {
            self.history_filters = previous;
            return Err(error);
        }
        Ok(())
    }

    /// Clamp values into supported ranges.
    pub fn validate(&mut self) {
        let r = &mut self.recording;
        r.fps = if r.fps >= 45 { 60 } else { 30 };
        r.countdown = r.countdown.min(10);
        if !r.quality_mbps.is_finite() {
            r.quality_mbps = 12.0;
        }
        r.quality_mbps = r.quality_mbps.clamp(1.0, 100.0);
        let g = &mut self.general;
        if !g.quick_access_timeout.is_finite() {
            g.quick_access_timeout = 6.0;
        }
        g.quick_access_timeout = g.quick_access_timeout.clamp(1.0, 600.0);
        if g.filename_template.trim().is_empty() {
            g.filename_template = crate::filename::DEFAULT_TEMPLATE.to_string();
        }
        self.beautify.validate();
        self.ai.validate();
        let t = &mut self.transcribe;
        t.cloud_model = t.cloud_model.trim().to_string();
        if t.cloud_model.is_empty() {
            t.cloud_model = DEFAULT_CLOUD_MODEL.to_string();
        }
    }

    /// Whether fresh captures also get a `.lumora` document: only when they
    /// are saved to disk at all.
    pub fn writes_editable_document(&self) -> bool {
        self.general.save_to_disk && self.general.save_editable_document
    }

    /// Resolved save folder for a given home directory.
    pub fn save_folder(&self, home: &Path) -> PathBuf {
        self.general.save_folder.clone().unwrap_or_else(|| home.join("Desktop"))
    }
}

impl Recording {
    /// Average bitrate (bits/s) for an output of `width`×`height` pixels,
    /// scaled from the 1080p reference and by frame rate.
    pub fn bitrate_for(&self, width: u32, height: u32) -> u64 {
        let px = f64::from(width) * f64::from(height);
        let reference = 1920.0 * 1080.0;
        let fps_factor = if self.fps >= 60 { 1.5 } else { 1.0 };
        let codec_factor = match self.codec {
            Codec::H264 => 1.0,
            Codec::Hevc => 0.7, // HEVC needs ~30 % less for the same quality.
        };
        (self.quality_mbps * 1_000_000.0 * (px / reference).max(0.05) * fps_factor * codec_factor) as u64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transcribe_section_defaults_for_old_files_and_round_trips() {
        let old = Settings::from_toml("[recording]\nfps = 30\n").unwrap();
        assert_eq!(old.transcribe, Transcribe::default());
        assert_eq!(old.transcribe.engine, TranscribeEngine::OnDevice);
        assert_eq!(old.transcribe.audio_source, TranscribeAudio::Mixed);
        assert!(old.transcribe.strict_on_device);
        assert_eq!(old.transcribe.cloud_model, "whisper-1");
        let mut s = Settings::default();
        s.transcribe.engine = TranscribeEngine::Cloud;
        s.transcribe.language = TranscribeLanguage::ZhCn;
        s.transcribe.audio_source = TranscribeAudio::Mic;
        s.transcribe.strict_on_device = false;
        let t = s.to_toml().unwrap();
        assert!(t.contains("[transcribe]") && t.contains("engine = \"cloud\"") && t.contains("language = \"zh-CN\""));
        assert_eq!(Settings::from_toml(&t).unwrap(), s);
        let blank = Settings::from_toml("[transcribe]\ncloud_model = \"  \"\nlanguage = \"en-US\"\n").unwrap();
        assert_eq!(blank.transcribe.cloud_model, "whisper-1");
        assert_eq!(blank.transcribe.language, TranscribeLanguage::EnUs);
    }

    #[test]
    fn subtitle_style_defaults_and_round_trips() {
        let old = Settings::from_toml("[transcribe]\nengine = \"cloud\"\n").unwrap();
        assert_eq!(old.transcribe.subtitle_style(), SubtitleStyle::default());
        let mut s = Settings::default();
        s.transcribe.set_subtitle_style(SubtitleStyle {
            size: SubtitleSize::Large,
            position: SubtitlePosition::Top,
            background: false,
        });
        let t = s.to_toml().unwrap();
        assert!(t.contains("subtitle_size = \"large\"") && t.contains("subtitle_position = \"top\""));
        let back = Settings::from_toml(&t).unwrap();
        assert_eq!(back.transcribe.subtitle_style(), s.transcribe.subtitle_style());
        assert!(!back.transcribe.subtitle_box);
    }

    #[test]
    fn transcribe_language_resolves_auto_from_ui() {
        use crate::i18n::Language;
        assert_eq!(TranscribeLanguage::Auto.locale(Language::ZhHans), "zh-CN");
        assert_eq!(TranscribeLanguage::Auto.locale(Language::ZhHant), "zh-TW");
        assert_eq!(TranscribeLanguage::Auto.locale(Language::En), "en-US");
        assert_eq!(TranscribeLanguage::ZhCn.locale(Language::En), "zh-CN");
        assert_eq!(TranscribeLanguage::EnUs.iso639(Language::ZhHans), "en");
        assert_eq!(TranscribeLanguage::Auto.iso639(Language::ZhHans), "zh");
    }

    #[test]
    fn defaults_round_trip() {
        let s = Settings::default();
        assert_eq!(s.general.language, LanguagePref::English);
        let t = s.to_toml().unwrap();
        assert!(t.contains("[shortcuts]"));
        assert!(t.contains("capture_area = \"⌥⇧4\""));
        assert_eq!(Settings::from_toml(&t).unwrap(), s);
    }

    #[test]
    fn language_defaults_to_english_and_preserves_old_choices() {
        let fresh = Settings::from_toml("[general]\ncopy_to_clipboard = false\n").unwrap();
        assert_eq!(fresh.general.language, LanguagePref::English);

        let old_system = Settings::from_toml("[general]\nlanguage = \"system\"\n").unwrap();
        assert_eq!(old_system.general.language, LanguagePref::System);

        let old_simplified = Settings::from_toml("[general]\nlanguage = \"zh-Hans\"\n").unwrap();
        assert_eq!(old_simplified.general.language, LanguagePref::SimplifiedChinese);

        let traditional = Settings::default();
        let toml = traditional.to_toml().unwrap();
        assert!(toml.contains("language = \"en\""));
        let mut selected = traditional;
        selected.general.language = LanguagePref::TraditionalChinese;
        let round_trip = Settings::from_toml(&selected.to_toml().unwrap()).unwrap();
        assert_eq!(round_trip.general.language, LanguagePref::TraditionalChinese);
    }

    #[test]
    fn pre_v05_capture_section_keeps_text_actions_panel_on() {
        let s = Settings::from_toml(
            r#"
            [capture]
            show_magnifier = false
            retina = false
            "#,
        )
        .unwrap();
        assert!(!s.capture.show_magnifier);
        assert!(s.capture.text_actions_panel);
        let off = Settings::from_toml("[capture]\ntext_actions_panel = false\n").unwrap();
        assert!(!off.capture.text_actions_panel);
    }

    #[test]
    fn keystroke_hud_defaults_off_for_old_files_and_round_trips() {
        use crate::keystroke::HudPosition;
        let old = Settings::from_toml("[recording]\nfps = 30\nshow_clicks = false\n").unwrap();
        assert!(!old.recording.keystroke_hud);
        assert_eq!(old.recording.keystroke_hud_position, HudPosition::BottomCenter);
        let mut s = Settings::default();
        s.recording.keystroke_hud = true;
        s.recording.keystroke_hud_position = HudPosition::TopCenter;
        let t = s.to_toml().unwrap();
        assert!(t.contains("keystroke_hud_position = \"top-center\""));
        assert_eq!(Settings::from_toml(&t).unwrap(), s);
        let future =
            Settings::from_toml("[recording]\nkeystroke_hud = true\nkeystroke_hud_position = \"middle\"\n").unwrap();
        assert!(future.recording.keystroke_hud);
        assert_eq!(future.recording.keystroke_hud_position, HudPosition::BottomCenter);
    }

    #[test]
    fn partial_files_fill_defaults_and_ignore_unknown() {
        let s = Settings::from_toml(
            r#"
            future_section = { x = 1 }
            [recording]
            fps = 30
            codec = "hevc"
            unknown_key = true
            "#,
        )
        .unwrap();
        assert_eq!(s.recording.fps, 30);
        assert_eq!(s.recording.codec, Codec::Hevc);
        assert!(s.recording.show_cursor);
        assert_eq!(s.general, General::default());
    }

    #[test]
    fn redact_section_defaults_for_old_files_and_round_trips() {
        let old = Settings::from_toml("[general]\ncopy_to_clipboard = false\n").unwrap();
        assert_eq!(old.redact, crate::redact::RedactSettings::default());
        let mut s = Settings::default();
        s.redact.ai_check = true;
        s.redact.mode = crate::annotate::RedactMode::Blur;
        let t = s.to_toml().unwrap();
        assert!(t.contains("[redact]") && t.contains("mode = \"blur\""));
        assert_eq!(Settings::from_toml(&t).unwrap(), s);
    }

    #[test]
    fn editable_document_defaults_on_for_old_files() {
        let old = Settings::from_toml("[general]\nsave_to_disk = true\ncopy_to_clipboard = false\n").unwrap();
        assert!(old.general.save_editable_document);
        assert!(old.writes_editable_document());
        let off = Settings::from_toml("[general]\nsave_editable_document = false\n").unwrap();
        assert!(!off.general.save_editable_document);
        assert!(!off.writes_editable_document());
        let no_disk = Settings::from_toml("[general]\nsave_to_disk = false\n").unwrap();
        assert!(no_disk.general.save_editable_document);
        assert!(!no_disk.writes_editable_document(), "never without save_to_disk");
    }

    #[test]
    fn validation_clamps() {
        let s = Settings::from_toml(
            "[recording]\nfps = 144\ncountdown = 99\nquality_mbps = 0.0\n[general]\nquick_access_timeout = -3.0\nfilename_template = \"  \"\n",
        )
        .unwrap();
        assert_eq!(s.recording.fps, 60);
        assert_eq!(s.recording.countdown, 10);
        assert_eq!(s.recording.quality_mbps, 1.0);
        assert_eq!(s.general.quick_access_timeout, 1.0);
        assert_eq!(s.general.filename_template, crate::filename::DEFAULT_TEMPLATE);
    }

    #[test]
    fn bad_shortcut_is_a_parse_error() {
        assert!(Settings::from_toml("[shortcuts]\ncapture_area = \"shift+a\"").is_err());
    }

    #[test]
    fn shortcuts_accessors() {
        let mut s = Shortcuts::default();
        assert_eq!(s.bound().len(), 8);
        s.set(Action::OpenFolder, None);
        assert_eq!(s.get(Action::OpenFolder), None);
        assert_eq!(s.bound().len(), 7);
    }

    #[test]
    fn saved_history_filters_survive_restart_and_failed_writes() {
        use crate::history::{
            Filter, HistoryFilters, HistoryOcrLength, HistoryStatus, HistoryTagStatus, HistoryTimeRange, Retention,
        };

        let dir = std::env::temp_dir().join(format!("lumora-filter-test-{}", std::process::id()));
        let path = Settings::path_in_home(&dir);
        let mut settings = Settings::from_toml("[history]\nretention = \"90d\"").unwrap();
        assert!(settings.history_filters.entries().is_empty());
        let filters = HistoryFilters {
            filter: Filter::Screenshots,
            time_range: HistoryTimeRange::Last7Days,
            status: HistoryStatus::WithOcr,
            tag_status: HistoryTagStatus::Tagged,
            ocr_length: HistoryOcrLength::Long,
            favorites_only: true,
            tag_filter: Some("待办".into()),
            untagged_only: false,
            text_only: true,
            no_text: false,
            query: "  Plan  截图 ".into(),
        };
        let mut saved = settings.history_filters.clone();
        saved.save("Review", filters.clone()).unwrap();
        saved.save("All", HistoryFilters::default()).unwrap();
        saved.save("Untagged", HistoryFilters { untagged_only: true, ..Default::default() }).unwrap();
        saved.save("No text", HistoryFilters { no_text: true, ..Default::default() }).unwrap();
        settings.save_history_filters(&path, saved).unwrap();
        let mut restored = Settings::load(&path).unwrap();
        assert_eq!(restored.history.retention, Retention::Days90);
        assert_eq!(restored.history_filters.entries()[0].filters, filters);
        assert_eq!(restored.history_filters.entries()[1].filters, HistoryFilters::default());
        assert!(restored.history_filters.entries()[2].filters.untagged_only);
        assert!(restored.history_filters.entries()[3].filters.no_text);

        let mut changed = restored.history_filters.clone();
        changed.rename(0, "本周").unwrap();
        assert!(changed.delete(3));
        assert!(changed.delete(2));
        assert!(changed.delete(1));
        // A regular file cannot serve as the parent directory.
        assert!(restored.save_history_filters(&path.join("bad.toml"), changed.clone()).is_err());
        assert_eq!(restored, settings);
        restored.save_history_filters(&path, changed.clone()).unwrap();
        assert_eq!(Settings::load(&path).unwrap().history_filters, changed);
        assert!(changed.delete(0));
        restored.save_history_filters(&path, changed).unwrap();
        assert!(Settings::load(&path).unwrap().history_filters.entries().is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn save_and_load_on_disk() {
        let dir = std::env::temp_dir().join(format!("lumora-settings-test-{}", std::process::id()));
        let path = Settings::path_in_home(&dir);
        assert!(Settings::load(&path).unwrap() == Settings::default(), "missing file → defaults");
        let mut s = Settings::default();
        s.general.save_folder = Some(PathBuf::from("/tmp/caps"));
        s.recording.microphone = true;
        s.history.retention = crate::history::Retention::Days180;
        s.history.protect_tagged = false;
        s.save(&path).unwrap();
        assert_eq!(Settings::load(&path).unwrap(), s);
        // Corrupt file is backed up and defaults returned.
        std::fs::write(&path, "this is = = not toml").unwrap();
        assert_eq!(Settings::load_or_default(&path), Settings::default());
        assert!(path.with_extension("toml.bak").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn v01_files_gain_v02_defaults() {
        // A v0.1 settings file has no capture_text, editor or language keys.
        let s = Settings::from_toml("[general]\nplay_sounds = false\n[shortcuts]\ncapture_area = \"⌥⇧4\"\n").unwrap();
        assert_eq!(s.shortcuts.capture_text, "⌥⇧2".parse().ok());
        assert!(!s.general.open_editor_after_capture);
        assert_eq!(s.general.language, LanguagePref::English);
        let t = Settings::default().to_toml().unwrap();
        assert!(t.contains("language = \"en\""));
        assert!(t.contains("capture_text = \"⌥⇧2\""));
    }

    #[test]
    fn v02_files_gain_beautify_defaults() {
        let s = Settings::from_toml("[general]\nplay_sounds = false\n[recording]\nfps = 30\n").unwrap();
        assert_eq!(s.beautify, BeautifyStyle::default());
        assert!(!s.general.play_sounds);
    }

    #[test]
    fn beautify_section_round_trips_and_validates() {
        use crate::beautify::{AspectRatio, Background, Rgba, WindowChrome};
        let mut s = Settings::default();
        s.beautify.enabled = true;
        s.beautify.background = Background::Solid(Rgba::new(10, 20, 30, 255));
        s.beautify.aspect = AspectRatio::R16x9;
        s.beautify.chrome = WindowChrome::MacDark;
        let t = s.to_toml().unwrap();
        assert!(t.contains("[beautify]"), "{t}");
        assert_eq!(Settings::from_toml(&t).unwrap(), s);
        let c = Settings::from_toml("[beautify]\npadding = 1000.0\naspect = \"9:16\"\n").unwrap();
        assert_eq!(c.beautify.padding, crate::beautify::MAX_PADDING);
        assert_eq!(c.beautify.aspect, AspectRatio::R9x16);
        assert!(c.beautify.shadow.enabled);
    }

    #[test]
    fn v03_files_gain_ai_defaults() {
        use crate::ai::{AiProvider, OutputLanguage};
        let s = Settings::from_toml("[general]\nplay_sounds = false\n[beautify]\nenabled = true\n").unwrap();
        assert_eq!(s.ai, AiSettings::default());
        assert!(!s.ai.enabled && !s.ai.send_image);
        let mut t = Settings::default();
        t.ai.enabled = true;
        t.ai.set_provider(AiProvider::Qwen);
        t.ai.output_language = OutputLanguage::SimplifiedChinese;
        let text = t.to_toml().unwrap();
        assert!(
            text.contains("[ai]")
                && text.contains("provider = \"qwen\"")
                && text.contains("output_language = \"zh-Hans\""),
            "{text}"
        );
        // (`keystroke_hud*` in [recording] is a display setting, not a key.)
        let secrets = text.lines().filter(|l| !l.starts_with("keystroke_hud"));
        assert!(!secrets.into_iter().any(|l| l.to_lowercase().contains("key")), "no API key in TOML");
        assert_eq!(Settings::from_toml(&text).unwrap(), t);
        let c = Settings::from_toml("[ai]\nprovider = \"ollama\"\ntemperature = 5.0\nbase_url = \"\"\n").unwrap();
        assert_eq!(c.ai.base_url, "http://localhost:11434/v1");
        assert_eq!(c.ai.model, "llama3.2");
        assert_eq!(c.ai.temperature, 2.0);
    }

    #[test]
    fn v05_files_gain_history_defaults() {
        use crate::history::Retention;
        let s = Settings::from_toml("[shortcuts]\nopen_folder = \"⌥⇧O\"\n[recording]\nfps = 30\n").unwrap();
        assert_eq!(s.history.retention, Retention::KeepAll);
        assert!(s.history.protect_favorites && s.history.protect_tagged);
        assert_eq!(s.shortcuts.history, "⌥⇧H".parse().ok());
        assert_eq!(s.shortcuts.scrolling_capture, "⌥⇧S".parse().ok());
        let mut t = Settings::default();
        t.history.retention = Retention::Days30;
        t.shortcuts.history = None;
        let text = t.to_toml().unwrap();
        assert!(text.contains("[history]") && text.contains("retention = \"30d\""), "{text}");
        assert!(text.contains("history = \"\""), "a cleared shortcut stays cleared: {text}");
        assert_eq!(Settings::from_toml(&text).unwrap(), t);
    }

    #[test]
    fn save_folder_defaults_to_desktop() {
        let s = Settings::default();
        assert_eq!(s.save_folder(Path::new("/Users/a")), PathBuf::from("/Users/a/Desktop"));
    }

    #[test]
    fn bitrate_scales() {
        let r = Recording { fps: 30, ..Recording::default() };
        assert_eq!(r.bitrate_for(1920, 1080), 12_000_000);
        assert!(r.bitrate_for(3840, 2160) > r.bitrate_for(1920, 1080) * 3);
        let hevc = Recording { codec: Codec::Hevc, ..r.clone() };
        assert!(hevc.bitrate_for(1920, 1080) < r.bitrate_for(1920, 1080));
    }

    #[test]
    fn launch_summary_lists_bound_main_shortcuts() {
        // Titles depend on the (global) UI language; check the shortcuts only.
        let mut s = Shortcuts::default();
        let full = s.launch_summary().unwrap();
        assert!(full.starts_with("⌥⇧4 "), "{full}");
        assert_eq!(full.matches("  ·  ").count(), 2, "{full}");
        assert!(full.contains("⌥⇧R") && full.contains("⌥⇧H"), "{full}");
        s.set(Action::RecordScreen, None);
        assert!(!s.launch_summary().unwrap().contains("⌥⇧R"));
        for a in Action::ALL {
            s.set(a, None);
        }
        assert_eq!(s.launch_summary(), None);
    }
}
