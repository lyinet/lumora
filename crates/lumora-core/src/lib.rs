//! # lumora-core
//!
//! Everything in Lumora that does not need to talk to the operating system
//! lives here, so it can be unit-tested on any host (CI runs these tests on
//! Linux as well as macOS).
//!
//! Coordinate convention: unless stated otherwise, geometry in this crate is
//! expressed in **global Quartz display space** — points, origin at the
//! top-left of the primary display, `y` growing downwards. This matches what
//! ScreenCaptureKit reports for window frames and what `CGDisplayBounds`
//! returns, so capture code never has to flip. The UI layer converts AppKit's
//! bottom-left coordinates into this space at the edge (see
//! [`geometry::flip_y`]).

pub mod action;
pub mod ai;
pub mod annotate;
pub mod beautify;
pub mod cleanup;
pub mod click_log;
pub mod clip;
pub mod color;
pub mod export;
pub mod extract;
pub mod filename;
pub mod format;
pub mod geometry;
pub mod history;
pub mod hotkey;
pub mod i18n;
pub mod install;
pub mod keystroke;
pub mod layout;
pub mod lumora_doc;
pub mod ocr;
pub mod ocr_rules;
pub mod onboarding;
pub mod recording;
pub mod redact;
pub mod scroll_capture;
pub mod scroll_trigger;
pub mod selection;
pub mod settings;
pub mod share;
pub mod snap;
pub mod spring;
pub mod stitch;
pub mod transcript;
pub mod tutorial;

pub use action::Action;
pub use geometry::{Point, Rect, Size};
pub use spring::Spring;
