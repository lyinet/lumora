//! Shared picker state. Hold only decoded pixels and a local color library.
//! Changing the current sample never changes either comparison color by itself.
use super::*;
use lumora_core::color::{Grade, Rgb8};
use lumora_core::history::palette::{
    Edit, Error, Library, Palette, Screenshot, FILE_NAME, MAX_COLORS, MAX_NAME, MAX_PALETTES,
};
use std::path::Path;

mod dialog;

#[derive(Clone, Copy)]
enum Format {
    Hex,
    Rgb,
    Hsl,
}

pub struct Panel {
    image: Screenshot,
    position: (usize, usize),
    sampled: bool,
    color: Rgb8,
    text: Rgb8,
    background: Rgb8,
    library: Option<Library>,
    active: usize,
    selected: Option<usize>,
}

fn reason(error: Error) -> String {
    match error {
        Error::Name => trf(Msg::HistoryPaletteNameInvalid, &[&MAX_NAME]),
        Error::TooManyColors => trf(Msg::HistoryPaletteColorLimit, &[&MAX_COLORS]),
        Error::TooManyPalettes => trf(Msg::HistoryPaletteLimit, &[&MAX_PALETTES]),
        Error::DuplicateName => tr(Msg::HistoryPaletteDuplicateName).into(),
        Error::DuplicateColor => tr(Msg::HistoryPaletteDuplicateColor).into(),
        Error::Selection => tr(Msg::HistoryPaletteLoad).into(),
        Error::Changed => tr(Msg::HistoryPaletteConflict).into(),
        Error::Read => tr(Msg::HistoryPaletteRead).into(),
        Error::Write => tr(Msg::HistoryPaletteWrite).into(),
    }
}

impl Panel {
    pub fn new(image: Screenshot, settings: Option<&Path>) -> Self {
        let library = settings.and_then(|p| Library::open(p.with_file_name(FILE_NAME)).ok());
        let (width, height) = image.dimensions();
        let position = (width / 2, height / 2);
        let color = image.pixel(position.0, position.1).expect("validated non-empty PNG");
        Self {
            image,
            position,
            sampled: true,
            color,
            text: color,
            background: Rgb8::new(255, 255, 255),
            library,
            active: 0,
            selected: None,
        }
    }

    pub fn show(self, mtm: MainThreadMarker, copy: fn(&str) -> bool) -> Result<(), Msg> {
        dialog::run(mtm, self, copy)
    }

    fn pick(&mut self, u: f64, v: f64) {
        if let Some(pos) = self.image.position(u, v) {
            self.sample(pos);
        }
    }

    fn step(&mut self, dx: isize, dy: isize) {
        let (x, y) = self.position;
        self.sample((x.saturating_add_signed(dx), y.saturating_add_signed(dy)));
    }

    fn sample(&mut self, position: (usize, usize)) {
        if let Some(color) = self.image.pixel(position.0, position.1) {
            self.position = position;
            self.color = color;
            self.sampled = true;
        }
    }

    fn value(&self, format: Format) -> String {
        match format {
            Format::Hex => self.color.hex(),
            Format::Rgb => self.color.css_rgb(),
            Format::Hsl => self.color.css_hsl(),
        }
    }

    fn copy(&self, format: Format, copy: fn(&str) -> bool) -> String {
        let value = self.value(format);
        if copy(&value) {
            trf(Msg::HistoryPaletteCopied, &[&value])
        } else {
            tr(Msg::TextCopyFailed).into()
        }
    }

    fn compare(&mut self, text: &str, background: &str) -> bool {
        let parse = |s: &str| {
            let s = s.trim();
            // Keep the prefix attached. Stripping it before from_hex trims
            // again would accept internal whitespace such as "# #000".
            if s.starts_with("##") {
                return None;
            }
            Rgb8::from_hex(s)
        };
        let (Some(a), Some(b)) = (parse(text), parse(background)) else { return false };
        self.text = a;
        self.background = b;
        true
    }

    fn report(&self) -> String {
        let result = self.text.contrast(self.background);
        let label = |grade| match grade {
            Grade::AAA => "AAA",
            Grade::AA => "AA",
            Grade::BelowAA => tr(Msg::HistoryPaletteBelow),
        };
        // Truncate for display so a value just below a threshold cannot
        // appear to meet it. Grade decisions use the original full ratio.
        let ratio = format!("{:.2}", (result.ratio * 100.).floor() / 100.);
        trf(Msg::HistoryPaletteRatio, &[&ratio, &label(result.normal), &label(result.large)])
    }

    fn palettes(&self) -> &[Palette] {
        self.library.as_ref().map_or(&[], Library::palettes)
    }

    fn palette(&self) -> Option<&Palette> {
        self.palettes().get(self.active)
    }

    fn switch(&mut self, index: usize) {
        if index < self.palettes().len() {
            self.active = index;
            self.selected = None;
        }
    }

    fn choose(&mut self, index: Option<usize>) {
        self.selected = None;
        if let Some(i) = index {
            if let Some(&color) = self.palette().and_then(|p| p.colors.get(i)) {
                self.selected = Some(i);
                self.color = color;
                self.sampled = false;
            }
        }
    }

    fn edit(&mut self, edit: Edit) -> Result<(), Error> {
        let after = match &edit {
            Edit::Create(..) => (self.palettes().len(), Some(0)),
            Edit::Delete(i) => (i.saturating_sub(1), None),
            Edit::Add(i, _) => (*i, self.palette().map(|p| p.colors.len())),
            Edit::Replace(i, j, _) => (*i, Some(*j)),
            Edit::Remove(i, _) => (*i, None),
            Edit::Rename(..) => (self.active, self.selected),
        };
        self.library.as_mut().ok_or(Error::Read)?.apply(edit)?;
        (self.active, self.selected) = after;
        Ok(())
    }
}
