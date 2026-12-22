//! Choosing, loading and checking the fonts the app draws with.
//!
//! Three things forced this to be more than `FontDefinitions::default()`.
//!
//! **egui's bundled fonts cannot draw the app's own labels.** The proportional
//! family is `Ubuntu-Light` with `NotoEmoji` and an icon font behind it; between
//! them they have no `⏎`, no `⌫`, no `✕` and no `→`. Every one of those was on
//! screen as a tofu box, including in the primary button.
//!
//! **There is no bold.** Only `Ubuntu-Light` and `Hack-Regular` ship, and
//! `RichText::strong()` is a *colour* in egui, not a weight -- so a type scale
//! with any emphasis in it needs a font file from somewhere.
//!
//! **A diff must stay column-aligned.** delta lays its output out for characters
//! of one width. [`crate::grid`] puts wide characters and those borrowed from
//! another font on their columns, but it cannot help where `i` and `M` differ,
//! and a proportional font silently ruins the thing the app exists to show.
//! Hence [`probe`], which measures rather than trusts.
//!
//! egui 0.36 rasterises through `skrifa`/`harfrust`, not `ab_glyph`, so `.ttc`
//! collections and variable fonts both load -- which is what makes the system
//! font usable at all on macOS, where nearly everything ships as a collection.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::io::{Read as _, Seek as _, SeekFrom};
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use egui::epaint::text::{Fonts, FontsView, TextOptions, VariationCoords};
use egui::{Color32, ColorImage, FontData, FontDefinitions, FontFamily, FontId, FontTweak, Vec2};
use read_fonts::TableProvider as _;
use serde::{Deserialize, Serialize};

/// Registered name of the heavier proportional face. It always exists as a
/// family, even when it resolves to the same bytes as the regular one: egui
/// panics if a `FontFamily::Name` has no entry.
const STRONG_FAMILY: &str = "strong";
/// Registered name of the family keyboard chords are drawn in: the system UI
/// font where there is one, then the proportional chain.
///
/// Of the bundled fonts none has `⌥`, only the icon font has `⌘`, and `⇧` is in
/// Hack, so a chord put together from them changes its face at every sign. The
/// system UI font has the whole Apple keyboard set and the letters beside it.
/// Other platforms spell their chords in words, which any interface font has.
const CHORD_FAMILY: &str = "chord";
const UI_REGULAR: &str = "ui-regular";
const UI_STRONG: &str = "ui-strong";
const MONO: &str = "mono";
/// The system UI font for the chords, registered only when the user has chosen
/// some other interface font: that one need not have the keyboard signs.
const UI_SYSTEM: &str = "ui-system";

/// The weight asked of a variable face for emphasis. Enough to read as heavier
/// at 13pt without turning into a headline.
const STRONG_WEIGHT: f32 = 560.0;
/// The optical size asked of a variable face, in points: that of a label.
///
/// San Francisco starts out as its display cut, drawn for 28 pt and up, and
/// that makes labels about 12 % narrower than its text cut does. A face uses its
/// nearest cut for a size it does not reach.
const OPTICAL_SIZE: f32 = 13.0;

pub fn strong_family() -> FontFamily {
    FontFamily::Name(STRONG_FAMILY.into())
}

pub fn chord_family() -> FontFamily {
    FontFamily::Name(CHORD_FAMILY.into())
}

/// One loadable face: a file plus which face inside it. The index matters --
/// macOS ships Menlo as four faces in one `.ttc`, and Iosevka as several dozen.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Face {
    pub family: String,
    pub path: PathBuf,
    pub index: u32,
}

/// What a font is chosen for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Purpose {
    /// The labels, headings and buttons.
    Interface,
    /// The diff and the panels.
    Diff,
}

impl Purpose {
    /// What the user reads for `choice`, where `None` is the font that comes
    /// with delgui.
    pub fn name_of(self, choice: Option<&Face>) -> &str {
        match (self, choice) {
            (_, Some(face)) => &face.family,
            (Self::Interface, None) => "Ubuntu Light (bundled)",
            (Self::Diff, None) => "Hack (bundled)",
        }
    }

    /// What egui calls that font.
    fn bundled(self) -> &'static str {
        match self {
            Self::Interface => "Ubuntu-Light",
            Self::Diff => "Hack",
        }
    }
}

/// A family as offered in the picker: the face to draw with, and a heavier
/// sibling if the family ships one as a separate file.
#[derive(Clone, Debug)]
pub struct Family {
    pub regular: Face,
    pub strong: Option<Face>,
    /// Whether its ordinary characters are all equally wide, as a diff needs them.
    pub fixed_pitch: bool,
}

impl Family {
    pub fn name(&self) -> &str {
        &self.regular.family
    }
}

/// macOS's system font. A 7.9 MB variable file carrying `wght` from 1 to 1000,
/// the Apple keyboard glyphs (`⌘⌥⇧⌫⏎`), and the shapes every other native app on
/// the machine is drawn with -- which is most of why the default look changes so
/// much. Loaded from the OS at runtime; nothing is redistributed.
#[cfg(target_os = "macos")]
const SYSTEM_UI_FONT: &str = "/System/Library/Fonts/SFNS.ttf";

/// The face used when the user has expressed no preference. `None` means
/// egui's bundled fonts, which is the honest answer everywhere but macOS: we
/// cannot know what a given Linux or Windows box has installed until the
/// catalogue scan finishes, and a font that changes one second after launch is
/// worse than one that never does.
pub fn default_ui_face() -> Option<Face> {
    #[cfg(target_os = "macos")]
    {
        static DEFAULT: OnceLock<Option<Face>> = OnceLock::new();
        DEFAULT
            .get_or_init(|| {
                std::path::Path::new(SYSTEM_UI_FONT).is_file().then(|| Face {
                    family: "System Font".into(),
                    path: SYSTEM_UI_FONT.into(),
                    index: 0,
                })
            })
            .clone()
    }
    #[cfg(not(target_os = "macos"))]
    None
}

/// Every family installed on the machine that text can be set in.
///
/// Costs a few hundred milliseconds on a warm cache and considerably more on a
/// cold one, so this belongs on a thread -- it exists to fill a picker, not to
/// hold up the first frame.
pub fn scan() -> Vec<Family> {
    let mut db = fontdb::Database::new();
    db.load_system_fonts();
    scan_from_db(&db)
}

fn preferred_family_name(face: &fontdb::FaceInfo) -> Option<&str> {
    // Prefer the English (US) family name over leading localized or dot-prefixed
    // Apple internal names (e.g. SFNS.ttf's first record is ".SF NS", followed by
    // Catalan, with "System Font" at English_UnitedStates).
    face.families
        .iter()
        .find(|(name, lang)| *lang == fontdb::Language::English_UnitedStates && !name.starts_with('.'))
        .or_else(|| face.families.iter().find(|(name, _)| !name.starts_with('.')))
        .map(|(name, _)| name.as_str())
}

fn stretch_rank(stretch: fontdb::Stretch) -> u8 {
    use fontdb::Stretch;
    match stretch {
        Stretch::Normal => 0,
        Stretch::SemiCondensed | Stretch::SemiExpanded => 1,
        Stretch::Condensed | Stretch::Expanded => 2,
        Stretch::ExtraCondensed | Stretch::ExtraExpanded => 3,
        Stretch::UltraCondensed | Stretch::UltraExpanded => 4,
    }
}

fn scan_from_db(db: &fontdb::Database) -> Vec<Family> {
    // Keyed by family name so several weights of the same family collapse into
    // one entry rather than flooding the list. Track (stretch_rank, weight, path)
    // for both regular and strong cuts so Normal stretch and closest weight win
    // regardless of filesystem enumeration order.
    struct Entry {
        regular_key: (u8, i32, PathBuf),
        strong_key: Option<(u8, i32, PathBuf)>,
        family: Family,
    }
    let mut families: BTreeMap<String, Entry> = BTreeMap::new();
    for face in db.faces() {
        let fontdb::Source::File(path) = &face.source else {
            continue; // in-memory faces have no path to remember in settings
        };
        let Some(name) = preferred_family_name(face) else {
            continue;
        };
        // Never seed a family with an italic face.
        if face.style != fontdb::Style::Normal {
            continue;
        }
        // Asked of every face and not of the family: that of Hoefler Text has a
        // face of ornaments, which would otherwise stand for it.
        let Some(fixed_pitch) = db.with_face_data(face.id, letters_are_fixed_pitch).flatten() else {
            continue;
        };
        let name = name.to_owned();
        let this = Face {
            family: name.clone(),
            path: path.clone(),
            index: face.index,
        };
        let weight = face.weight.0;
        let stretch = stretch_rank(face.stretch);
        // Prefer <= 500 (so Medium 500 beats Bold 700, and SF Mono's 295 wins over heavy cuts).
        let regular_score = (stretch, (400i32 - weight as i32).abs() + if weight > 500 { 1000 } else { 0 }, path.clone());
        let entry = families.entry(name).or_insert_with(|| Entry {
            regular_key: regular_score.clone(),
            strong_key: None,
            family: Family { regular: this.clone(), strong: None, fixed_pitch },
        });
        if regular_score < entry.regular_key {
            entry.regular_key = regular_score;
            (entry.family.regular, entry.family.fixed_pitch) = (this.clone(), fixed_pitch);
        }
        if (560..=760).contains(&weight) {
            let strong_score = (stretch, (600i32 - weight as i32).abs(), path.clone());
            if entry.strong_key.as_ref().is_none_or(|best| strong_score < *best) {
                entry.strong_key = Some(strong_score);
                entry.family.strong = Some(this);
            }
        }
    }
    let mut out: Vec<Family> = families.into_values().map(|entry| entry.family).collect();
    out.sort_by_key(|f| f.name().to_lowercase());
    out
}

/// Whether the letters of a face are all equally wide, or `None` if it has none
/// to read text in. That is decided by what it draws for them and not by its
/// name: a font of Braille or emoji has no letters, and one of symbols has
/// pictures in their place.
fn letters_are_fixed_pitch(data: &[u8], index: u32) -> Option<bool> {
    let font = read_fonts::FontRef::from_index(data, index).ok()?;
    // Reject bitmap-only fonts (e.g. `.otb`) that have no outline tables skrifa can draw.
    if font.glyf().is_err() && font.cff().is_err() && font.cff2().is_err() {
        return None;
    }
    let (_, record, characters) = font.cmap().ok()?.best_subtable()?;
    let has = |c: char| characters.map_codepoint(c).is_some();
    if record.is_symbol() || !('A'..='Z').chain('a'..='z').all(has) {
        return None;
    }
    let widths = font.hmtx().ok()?;
    let width = |c| characters.map_codepoint(c).and_then(|glyph| widths.advance(glyph));
    let space = width(' ').filter(|&space| space > 0)?;
    Some(ALIKE_IF_FIXED_PITCH.chars().all(|c| width(c) == Some(space)))
}

/// Read a face and confirm the bytes parse. They hold no other face.
///
/// The check is not paranoia: `FontsImpl::new` *panics* on data it cannot
/// parse, one pass after `set_fonts` was called, from inside eframe's event
/// loop. Without this, picking a bitmap-only or `.dfont` file from the list
/// would take the app down with a backtrace pointing at epaint.
pub fn load(face: &Face) -> Option<Cow<'static, [u8]>> {
    let read = || {
        let bytes = read_face(face).ok()?;
        let parsed = read_fonts::FontRef::new(&bytes).ok()?;
        if parsed.glyf().is_err() && parsed.cff().is_err() && parsed.cff2().is_err() {
            return None;
        }
        Some(bytes)
    };
    if default_ui_face().as_ref() != Some(face) {
        return read().map(Cow::Owned);
    }
    // Two or three fonts of the set are cuts of this one file, and epaint keeps
    // a copy of its own of every font whose bytes it is not lent for good.
    // Cache only successful reads so a transient I/O error does not persist for the whole session.
    static SYSTEM: OnceLock<Vec<u8>> = OnceLock::new();
    if let Some(bytes) = SYSTEM.get() {
        return Some(Cow::Borrowed(bytes.as_slice()));
    }
    let bytes = read()?;
    let _ = SYSTEM.set(bytes);
    SYSTEM.get().map(|bytes| Cow::Borrowed(bytes.as_slice()))
}

/// Maximum single font or collection size read from disk (256 MiB).
const MAX_FONT_BYTES: u64 = 256 * 1024 * 1024;

/// The bytes of `face` as a font file of its own. A collection can hold
/// hundreds of faces in half a gigabyte, and one needs a few megabytes of it.
fn read_face(face: &Face) -> std::io::Result<Vec<u8>> {
    let mut file = std::fs::File::open(&face.path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Err(std::io::ErrorKind::InvalidInput.into());
    }
    let size = metadata.len();
    if size > MAX_FONT_BYTES {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    // Stops at the end of the file, whatever a damaged one says about lengths.
    let mut read = |offset: u64, len: u64| {
        if offset > size || len > size - offset {
            return Err(std::io::Error::from(std::io::ErrorKind::UnexpectedEof));
        }
        let mut bytes = Vec::with_capacity(usize::try_from(len).map_err(|_| std::io::ErrorKind::InvalidData)?);
        file.seek(SeekFrom::Start(offset))?;
        (&file).take(len).read_to_end(&mut bytes)?;
        if bytes.len() as u64 != len {
            return Err(std::io::ErrorKind::UnexpectedEof.into());
        }
        Ok(bytes)
    };
    let number = |bytes: &[u8], at: usize| {
        let digits = bytes.get(at..).and_then(|bytes| bytes.first_chunk()).ok_or(std::io::ErrorKind::UnexpectedEof)?;
        Ok::<_, std::io::Error>(u64::from(u32::from_be_bytes(*digits)))
    };
    if size < 4 || read(0, 4)? != b"ttcf" {
        return read(0, size);
    }
    let num_fonts = number(&read(8, 4)?, 0)?;
    if u64::from(face.index) >= num_fonts {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    // Where the list of tables is that belong to this face. Its first line ends
    // with how many there are, and the others are a name, a sum, a place and a
    // length, which all but the place are the same in a file of its own.
    let start = number(&read(12 + 4 * u64::from(face.index), 4)?, 0)?;
    let count = number(&read(start, 8)?, 4)? >> 16;
    let dir_len = count.checked_mul(16).and_then(|n| n.checked_add(12)).ok_or(std::io::ErrorKind::InvalidData)?;
    let cap = size.saturating_mul(2).min(MAX_FONT_BYTES);
    if dir_len > cap {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    let mut font = read(start, dir_len)?;
    for line in (12..font.len()).step_by(16) {
        let table_offset = number(&font, line + 8)?;
        let table_len = number(&font, line + 12)?;
        let padded = (font.len() as u64).next_multiple_of(4);
        // Check size budget *before* allocating/reading the table.
        if padded.checked_add(table_len).is_none_or(|total| total > cap) {
            return Err(std::io::ErrorKind::InvalidData.into());
        }
        let table = read(table_offset, table_len)?;
        font.resize(usize::try_from(padded).map_err(|_| std::io::ErrorKind::InvalidData)?, 0);
        let place = u32::try_from(font.len()).map_err(|_| std::io::ErrorKind::InvalidData)?.to_be_bytes();
        font[line + 8..][..4].copy_from_slice(&place);
        font.extend(table);
    }
    Ok(font)
}

fn ui_font(bytes: Cow<'static, [u8]>, weight: Option<f32>) -> Arc<FontData> {
    // An axis the face does not have is ignored, which is the correct
    // degradation: emphasis then falls back to the regular cut.
    let mut coords = VariationCoords::new([(b"opsz", OPTICAL_SIZE)]);
    if let Some(weight) = weight {
        coords.push(b"wght", weight);
    }
    Arc::new(FontData { font: bytes, index: 0, tweak: FontTweak { coords, ..FontTweak::default() } })
}

fn mono_font(bytes: Cow<'static, [u8]>) -> Arc<FontData> {
    // Do not pin `opsz` on monospace diff faces so harfrust matches epaint's
    // `glyph_width` probe on variable monospace fonts.
    Arc::new(FontData { font: bytes, index: 0, tweak: FontTweak::default() })
}

/// Everything the installed fonts depend on. They have to be installed again
/// when it changes.
#[derive(Clone, PartialEq, Debug)]
pub struct FontSet {
    /// The interface face, or `None` for the bundled one.
    pub ui: Option<Face>,
    /// A heavier cut of it, where the family has one in a file of its own.
    pub ui_strong: Option<Face>,
    /// The face of the diff and the panels, or `None` for the bundled one.
    pub mono: Option<Face>,
    /// How many columns a tab takes. The diff has none, because delta writes
    /// spaces for them, so the panels only match it if both use one number.
    pub tab_width: usize,
}

impl FontSet {
    /// Build the font definitions: the user's choices in front, egui's bundled
    /// fonts behind them as a fallback chain.
    pub fn definitions(&self) -> FontDefinitions {
        self.definitions_with(default_ui_face())
    }

    fn definitions_with(&self, system: Option<Face>) -> FontDefinitions {
        let mut defs = FontDefinitions::default();
        let mut proportional = Vec::new();
        let mut strong = Vec::new();

        if let Some(face) = &self.ui
            && let Some(bytes) = load(face)
        {
            // A separate bold file wins over a variation axis, because a real
            // designed cut beats an interpolated one.
            let heavy = match self.ui_strong.as_ref().and_then(load) {
                Some(heavy) => ui_font(heavy, None),
                None => ui_font(bytes.clone(), Some(STRONG_WEIGHT)),
            };
            defs.font_data.insert(UI_REGULAR.into(), ui_font(bytes, None));
            defs.font_data.insert(UI_STRONG.into(), heavy);
            proportional.push(UI_REGULAR.to_owned());
            strong.push(UI_STRONG.to_owned());
        }
        if let Some(face) = &self.mono
            && let Some(bytes) = load(face)
        {
            defs.font_data.insert(MONO.into(), mono_font(bytes));
            defs.families.entry(FontFamily::Monospace).or_default().insert(0, MONO.to_owned());
        }

        // `Hack` is deliberately in the *proportional* chain too. egui does not
        // put it there, which is why arrows and box-drawing characters in
        // ordinary labels came out as tofu. Behind the bundled text face, or
        // every label would be set in a fixed-width one.
        let mut bundled = defs.families[&FontFamily::Proportional].clone();
        bundled.insert(1, "Hack".to_owned());
        proportional.extend(bundled);
        strong.extend(proportional.iter().cloned());
        let mut chord = proportional.clone();
        if let Some(system) = system.filter(|system| self.ui.as_ref() != Some(system))
            && let Some(bytes) = load(&system)
        {
            defs.font_data.insert(UI_SYSTEM.into(), ui_font(bytes, None));
            chord.insert(0, UI_SYSTEM.to_owned());
        }
        defs.families.insert(chord_family(), chord);
        defs.families.insert(FontFamily::Proportional, proportional);
        defs.families.insert(strong_family(), strong);
        // A tab is as wide as the font that draws it says, whichever that is.
        for data in defs.font_data.values_mut() {
            Arc::make_mut(data).tweak.tab_size = self.tab_width as f32;
        }
        defs
    }
}

/// The font definitions a computer without a system UI font gets, which is what
/// every Linux one is, for tests that must not depend on installed fonts.
/// Cached once per process, so that a test which checks layout or modal
/// behaviour does not build them for every `egui::Context`.
#[cfg(test)]
pub fn test_definitions() -> FontDefinitions {
    static DEFS: OnceLock<FontDefinitions> = OnceLock::new();
    DEFS.get_or_init(|| BUNDLED_ONLY.definitions_with(None)).clone()
}

#[cfg(test)]
const BUNDLED_ONLY: FontSet =
    FontSet { ui: None, ui_strong: None, mono: None, tab_width: delgui_core::delta::DEFAULT_TAB_WIDTH };

/// What a chosen font is actually capable of, measured rather than assumed.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Probe {
    /// The width of a space, which is that of a column.
    pub space: f32,
    /// Ordinary characters all advance by that width. Those outside ASCII need
    /// not: [`crate::grid`] puts each on its own column.
    pub fixed_pitch: bool,
}

/// Characters that differ in width wherever any do.
const ALIKE_IF_FIXED_PITCH: &str = "iMW0#l|_@";

/// Measure the monospace family as installed.
///
/// Deliberately does not use `Fonts::has_glyph`: it compares against the
/// replacement face and so reports *every* glyph as missing whenever the chosen
/// font also supplies `◻`, which the common ones do. A width of zero is the
/// reliable signal.
impl Probe {
    pub fn measure(fonts: &mut FontsView<'_>, font: &FontId) -> Self {
        let space = fonts.glyph_width(font, ' ');
        let fixed_pitch = space > 0.0
            && ALIKE_IF_FIXED_PITCH.chars().all(|c| (fonts.glyph_width(font, c) - space).abs() < 0.01);
        Self { space, fixed_pitch }
    }
}

pub fn probe(ctx: &egui::Context, font: &FontId) -> Probe {
    ctx.fonts_mut(|fonts| Probe::measure(fonts, font))
}

/// How a [`Specimen`] is drawn.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct SpecimenStyle {
    pub size: f32,
    /// A text that would be wider is drawn smaller.
    pub max_width: f32,
    pub pixels_per_point: f32,
    pub options: TextOptions,
}

/// A short text in a font the app has not installed.
///
/// It is a picture, because a font that is given to egui makes it build all the
/// others anew, and shape everything on screen again.
pub struct Specimen {
    /// White, to be tinted with the colour of the text.
    pub image: ColorImage,
    /// Where its top left corner is, seen from where the text begins on its
    /// baseline, in points.
    pub offset: Vec2,
}

impl Specimen {
    /// Draw the name of `choice` in the font it names, or `None` if that lacks
    /// one of the characters.
    ///
    /// Reads the whole face, and a Chinese one can have fifty megabytes, so this
    /// belongs on a thread of its own.
    pub fn of_name(purpose: Purpose, choice: Option<&Face>, style: &SpecimenStyle) -> Option<Self> {
        let data = match choice {
            Some(face) => ui_font(load(face)?, None),
            None => FontDefinitions::default().font_data.remove(purpose.bundled())?,
        };
        let name = purpose.name_of(choice);
        let characters = read_fonts::FontRef::new(&data.font).ok()?.cmap().ok()?;
        if name.chars().any(|c| characters.map_codepoint(c).is_none()) {
            return None;
        }
        let mut definitions = FontDefinitions::empty();
        definitions.families.insert(FontFamily::Proportional, vec![UI_REGULAR.to_owned()]);
        definitions.font_data.insert(UI_REGULAR.to_owned(), data);
        // The width of the texture the letters are drawn on, most of it unused.
        let options = TextOptions { max_texture_side: 1024, ..style.options };
        let mut fonts = Fonts::new(options, definitions);
        let mut lay_out = |size: f32| {
            fonts.with_pixels_per_point(style.pixels_per_point)
                .layout_no_wrap(name.to_owned(), FontId::proportional(size), Color32::WHITE)
        };
        let mut galley = lay_out(style.size);
        if galley.size().x > style.max_width {
            galley = lay_out(style.size * style.max_width / galley.size().x);
        }

        // Everything from here on is in pixels.
        let pixel = |points: f32| (points * style.pixels_per_point).round() as i32;
        let letters: Vec<([i32; 2], [u16; 2], [u16; 2])> = galley.rows.first()?.glyphs.iter()
            .filter(|glyph| !glyph.uv_rect.is_nothing())
            .map(|glyph| {
                let at = [pixel(glyph.pos.x + glyph.uv_rect.offset.x), pixel(glyph.uv_rect.offset.y)];
                (at, glyph.uv_rect.min, glyph.uv_rect.max)
            })
            .collect();
        let edge = |axis: usize, far: bool| {
            let edges = letters.iter().map(|(at, min, max)| at[axis] + if far { i32::from(max[axis] - min[axis]) } else { 0 });
            if far { edges.max() } else { edges.min() }
        };
        // Some fonts have letters that reach far out of their line.
        let (reach, end) = (2 * pixel(style.size), pixel(style.max_width));
        let (left, top) = (edge(0, false)?.max(-reach), edge(1, false)?.max(-reach));
        let (right, bottom) = (edge(0, true)?.min(end + reach), edge(1, true)?.min(reach));
        let [width, height] = [right - left, bottom - top].map(|side| usize::try_from(side).unwrap_or(0));
        let mut image = ColorImage::filled([width, height], Color32::TRANSPARENT);
        let atlas = fonts.image();
        for ([x, y], min, max) in letters {
            for (v, y) in (min[1]..max[1]).zip(y - top..) {
                for (u, x) in (min[0]..max[0]).zip(x - left..) {
                    let (Ok(x), Ok(y)) = (usize::try_from(x), usize::try_from(y)) else { continue };
                    if x < width && y < height {
                        // Letters that touch share the pixels between them.
                        let alpha = image[(x, y)].a().max(atlas[(u.into(), v.into())].a());
                        image[(x, y)] = Color32::from_white_alpha(alpha);
                    }
                }
            }
        }
        let offset = Vec2::new(left as f32, top as f32) / style.pixels_per_point;
        (width > 0 && height > 0).then_some(Self { image, offset })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn covers(data: &FontData, c: char) -> bool {
        let font = read_fonts::FontRef::from_index(&data.font, data.index).expect("a font that parses");
        font.cmap().is_ok_and(|cmap| cmap.map_codepoint(c).is_some())
    }

    /// The font that draws `c`: egui takes the first one in the family that has it.
    fn drawn_by<'a>(defs: &'a FontDefinitions, family: &FontFamily, c: char) -> Option<&'a str> {
        let mut names = defs.families[family].iter().map(String::as_str);
        names.find(|name| covers(&defs.font_data[*name], c))
    }

    /// A font file that is the same on every computer: the bundled Hack.
    fn a_font_file(dir: &tempfile::TempDir, name: &str) -> Face {
        let path = dir.path().join(name);
        std::fs::write(&path, &FontDefinitions::default().font_data["Hack"].font).unwrap();
        Face { family: name.into(), path, index: 0 }
    }

    /// egui panics -- inside eframe's event loop, one pass after the call -- if a
    /// family names a font that is not in `font_data`, or if a `FontFamily::Name`
    /// has no entry at all. Both are easy to reach by editing `definitions`.
    #[test]
    fn every_family_names_only_fonts_that_exist() {
        let dir = tempfile::tempdir().unwrap();
        let (ui, mono) = (a_font_file(&dir, "ui.ttf"), a_font_file(&dir, "mono.ttf"));
        let chosen = FontSet { ui: Some(ui.clone()), ui_strong: Some(ui), mono: Some(mono), tab_width: 4 };
        let sets = [
            BUNDLED_ONLY.definitions(),
            FontSet { ui: default_ui_face(), ..BUNDLED_ONLY }.definitions(),
            chosen.definitions(),
            test_definitions(),
        ];
        for defs in sets {
            for family in [FontFamily::Proportional, FontFamily::Monospace, strong_family(), chord_family()] {
                let names = defs.families.get(&family).unwrap_or_else(|| {
                    panic!("family {family:?} has no entry, which egui treats as fatal")
                });
                assert!(!names.is_empty(), "family {family:?} is empty");
                for name in names {
                    assert!(
                        defs.font_data.contains_key(name),
                        "family {family:?} names {name:?}, which is not registered"
                    );
                }
            }
        }
    }

    /// Without a system UI font, which is every Linux computer.
    #[test]
    fn labels_are_set_in_a_proportional_face_and_borrow_only_what_it_lacks() {
        let dir = tempfile::tempdir().unwrap();
        let chosen = FontSet { ui: Some(a_font_file(&dir, "chosen.ttf")), ..BUNDLED_ONLY };
        for (family, own) in [(FontFamily::Proportional, UI_REGULAR), (strong_family(), UI_STRONG)] {
            let defs = BUNDLED_ONLY.definitions_with(None);
            for c in ('a'..='z').chain('A'..='Z').chain('0'..='9').chain("ÄÖÜäöüß…–“”&,.()".chars()) {
                assert_eq!(drawn_by(&defs, &family, c), Some("Ubuntu-Light"), "{c:?} in {family:?}");
            }
            for c in "→↓│┊".chars() {
                assert_eq!(drawn_by(&defs, &family, c), Some("Hack"), "{c:?} in {family:?}");
            }
            assert_eq!(drawn_by(&chosen.definitions_with(None), &family, 'a'), Some(own), "a choice comes first");
        }
        let ctx = egui::Context::default();
        ctx.set_fonts(test_definitions());
        ctx.begin_pass(Default::default());
        let probe = |family| probe(&ctx, &FontId::new(13.0, family)).fixed_pitch;
        assert!(!probe(FontFamily::Proportional), "the interface is in a fixed-width face");
        assert!(probe(FontFamily::Monospace), "the diff is not");
        ctx.end_pass().textures_delta.clear();
    }

    /// Signs from different fonts differ in weight, size and height, side by
    /// side in one shortcut.
    #[test]
    fn a_chord_is_drawn_in_one_face() {
        let faces = |defs: &FontDefinitions, label: &str| {
            let mut faces: Vec<_> = label.chars().map(|c| drawn_by(defs, &chord_family(), c).map(str::to_owned)).collect();
            faces.dedup();
            faces
        };
        let elsewhere = BUNDLED_ONLY.definitions_with(None);
        for binding in crate::keys::bindings() {
            assert_eq!(faces(&elsewhere, &binding.other), [Some("Ubuntu-Light".to_owned())], "{}", binding.other);
        }

        // On macOS with the default interface font, and with one that has only
        // some of the signs.
        let Some(system) = default_ui_face() else { return };
        let dir = tempfile::tempdir().unwrap();
        let labels = crate::keys::bindings().iter().map(|b| b.mac.as_str()).chain([crate::hotkey::CHORD.0]);
        for label in labels {
            for (ui, own) in [(system.clone(), UI_REGULAR), (a_font_file(&dir, "chosen.ttf"), UI_SYSTEM)] {
                let defs = FontSet { ui: Some(ui), ..BUNDLED_ONLY }.definitions();
                assert_eq!(faces(&defs, label), [Some(own.to_owned())], "{label}");
            }
        }
    }

    #[test]
    fn a_system_ui_font_draws_the_chords_whatever_draws_the_labels() {
        let dir = tempfile::tempdir().unwrap();
        let (system, chosen) = (a_font_file(&dir, "system.ttf"), a_font_file(&dir, "chosen.ttf"));
        let defs = FontSet { ui: Some(chosen), ..BUNDLED_ONLY }.definitions_with(Some(system.clone()));
        assert_eq!(drawn_by(&defs, &chord_family(), '⇧'), Some(UI_SYSTEM));
        assert_eq!(drawn_by(&defs, &FontFamily::Proportional, '⇧'), Some(UI_REGULAR));
        // Not a second time when it draws the labels as well.
        let defs = FontSet { ui: Some(system.clone()), ..BUNDLED_ONLY }.definitions_with(Some(system));
        assert_eq!(drawn_by(&defs, &chord_family(), '⇧'), Some(UI_REGULAR));
        assert!(!defs.font_data.contains_key(UI_SYSTEM));
    }

    #[test]
    fn a_variable_interface_font_is_asked_for_its_text_cut() {
        let dir = tempfile::tempdir().unwrap();
        let defs = FontSet { ui: Some(a_font_file(&dir, "ui.ttf")), ..BUNDLED_ONLY }.definitions_with(None);
        let coords = |name: &str| defs.font_data[name].tweak.coords.clone();
        assert_eq!(coords(UI_REGULAR), VariationCoords::new([(b"opsz", 13.0)]));
        assert_eq!(coords(UI_STRONG), VariationCoords::new([(b"opsz", 13.0), (b"wght", STRONG_WEIGHT)]));

        // What that does to the one font it is for.
        let Some(system) = default_ui_face() else { return };
        let width = |change: fn(&mut VariationCoords)| {
            let mut defs = FontSet { ui: Some(system.clone()), ..BUNDLED_ONLY }.definitions();
            change(&mut Arc::make_mut(defs.font_data.get_mut(UI_REGULAR).unwrap()).tweak.coords);
            let ctx = egui::Context::default();
            ctx.set_fonts(defs);
            ctx.begin_pass(Default::default());
            let text = "Ignore lines matching".to_owned();
            let size = ctx.fonts_mut(|f| f.layout_no_wrap(text, FontId::proportional(13.0), egui::Color32::WHITE).size());
            ctx.end_pass().textures_delta.clear();
            size.x
        };
        let (text, display) = (width(|_| {}), width(VariationCoords::clear));
        assert!(text > display * 1.05, "{text} pt wide, and {display} pt in the cut for headlines");
    }

    /// Its cuts are fonts of their own to egui, which copies what it is not lent.
    #[test]
    fn the_system_font_is_read_once_and_shared_by_its_cuts() {
        let Some(system) = default_ui_face() else { return };
        let defs = FontSet { ui: Some(system.clone()), ..BUNDLED_ONLY }.definitions();
        let again = FontSet { ui: None, ..BUNDLED_ONLY }.definitions();
        let lent = |data: &FontData| match &data.font {
            Cow::Borrowed(bytes) => bytes.as_ptr(),
            Cow::Owned(bytes) => panic!("{} bytes that egui has to copy", bytes.len()),
        };
        let regular = lent(&defs.font_data[UI_REGULAR]);
        assert_eq!(regular, lent(&defs.font_data[UI_STRONG]));
        assert_eq!(regular, lent(&again.font_data[UI_SYSTEM]), "read again for the next font set");
    }

    #[test]
    fn a_tab_has_the_same_width_in_every_font() {
        let dir = tempfile::tempdir().unwrap();
        for tab_width in [1, 4, 8] {
            let mono = Some(a_font_file(&dir, "mono.ttf"));
            let defs = FontSet { mono, tab_width, ..BUNDLED_ONLY }.definitions();
            for (name, data) in &defs.font_data {
                assert_eq!(data.tweak.tab_size, tab_width as f32, "{name}");
            }
        }
    }

    /// The default face is loaded before the first frame, so a path that does not
    /// parse would take the app down at launch rather than at a picker click.
    #[test]
    fn the_default_interface_face_loads_if_there_is_one() {
        if let Some(face) = default_ui_face() {
            assert!(
                load(&face).is_some(),
                "{} did not parse",
                face.path.display()
            );
        }
    }

    /// Fonts are judged by what they draw. These are the bundled ones, in files
    /// whose names say nothing.
    #[test]
    fn a_scan_offers_the_fonts_that_have_letters_and_knows_the_fixed_width_ones() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = fontdb::Database::new();
        for (font, name) in [("NotoEmoji-Regular", "a"), ("Hack", "b"), ("emoji-icon-font", "c"), ("Ubuntu-Light", "d")] {
            let path = dir.path().join(name);
            std::fs::write(&path, &FontDefinitions::default().font_data[font].font).unwrap();
            db.load_font_file(path).unwrap();
        }
        assert_eq!(db.len(), 4);
        let mut offered: Vec<_> = scan_from_db(&db).into_iter().map(|family| (family.regular.path, family.fixed_pitch)).collect();
        offered.sort();
        assert_eq!(offered, [(dir.path().join("b"), true), (dir.path().join("d"), false)]);
    }

    /// Hoefler Text comes with a second file of the same name and weight that has
    /// pictures where the letters should be.
    #[test]
    fn a_face_of_ornaments_does_not_stand_for_its_family() {
        let dir = tempfile::tempdir().unwrap();
        let text = a_font_file(&dir, "text.ttf").path;
        let ornaments = dir.path().join("ornaments.ttf");
        let mut bytes = std::fs::read(&text).unwrap();
        let tables = read_fonts::FontRef::new(&bytes).unwrap().table_directory().table_records().to_vec();
        let cmap = tables.iter().find(|table| table.tag() == *b"cmap").unwrap().offset() as usize;
        // The second character map is the Windows one. Its kind, two bytes in,
        // turns from Unicode into symbols.
        assert_eq!(bytes[cmap + 12..cmap + 16], [0, 3, 0, 1]);
        bytes[cmap + 15] = 0;
        std::fs::write(&ornaments, bytes).unwrap();

        let mut db = fontdb::Database::new();
        db.load_font_file(&ornaments).unwrap();
        assert!(scan_from_db(&db).is_empty(), "it is offered as a font for text");
        db.load_font_file(&text).unwrap();
        let [family] = &scan_from_db(&db)[..] else { panic!("two files of one family") };
        assert_eq!(family.regular.path, text);
    }

    /// The bundled fonts one after the other, as a collection file.
    #[test]
    fn a_face_is_read_from_a_collection_without_the_others() {
        let dir = tempfile::tempdir().unwrap();
        let bundled = FontDefinitions::default().font_data;
        let names = ["Hack", "Ubuntu-Light", "NotoEmoji-Regular"];
        let mut collection = [&b"ttcf\0\x01\0\0"[..], &(names.len() as u32).to_be_bytes(), &[0; 12]].concat();
        for (index, name) in names.into_iter().enumerate() {
            let start = collection.len();
            collection[12 + 4 * index..][..4].copy_from_slice(&(start as u32).to_be_bytes());
            collection.extend_from_slice(&bundled[name].font);
            let tables = read_fonts::FontRef::new(&bundled[name].font).unwrap().table_directory().table_records().len();
            // Its tables are found from the start of the whole file now.
            for place in (0..tables).map(|table| start + 12 + 16 * table + 8) {
                let moved = u32::from_be_bytes(collection[place..place + 4].try_into().unwrap()) + start as u32;
                collection[place..place + 4].copy_from_slice(&moved.to_be_bytes());
            }
        }
        let path = dir.path().join("all.ttc");
        std::fs::write(&path, &collection).unwrap();

        for (index, name) in names.into_iter().enumerate() {
            let read = load(&Face { family: name.into(), path: path.clone(), index: index as u32 }).unwrap();
            assert!(read.len() < bundled[name].font.len() + 100, "{} bytes for {name}", read.len());
            let [read, original] = [&read[..], &bundled[name].font].map(|bytes| read_fonts::FontRef::new(bytes).unwrap());
            for table in original.table_directory().table_records() {
                let [read, original] = [&read, &original].map(|font| font.table_data(table.tag()).unwrap());
                assert_eq!(read.as_bytes(), original.as_bytes(), "{} of {name}", table.tag());
            }
        }
        for index in [3, u32::MAX / 4] {
            assert!(load(&Face { family: "none".into(), path: path.clone(), index }).is_none());
        }
        // A thousand tables that are all the whole file.
        let start = collection.len();
        let mut endless = collection.clone();
        endless[12..16].copy_from_slice(&(start as u32).to_be_bytes());
        endless.extend([0, 1, 0, 0, 3, 232, 0, 0, 0, 0, 0, 0]);
        for _ in 0..1000 {
            endless.extend([&b"glyf\0\0\0\0\0\0\0\0"[..], &(start as u32).to_be_bytes()].concat());
        }
        std::fs::write(&path, endless).unwrap();
        let error = read_face(&Face { family: "endless".into(), path: path.clone(), index: 0 }).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
        // Cut off in the middle, and followed by nothing it promises.
        for len in [3, 11, 14, 40, 200, 100_000] {
            std::fs::write(&path, &collection[..len]).unwrap();
            assert!(load(&Face { family: "cut".into(), path: path.clone(), index: 1 }).is_none(), "{len} bytes are a font");
        }
    }

    #[test]
    fn a_name_is_drawn_in_the_font_it_names() {
        let dir = tempfile::tempdir().unwrap();
        let style = SpecimenStyle { size: 13.0, max_width: 500.0, pixels_per_point: 2.0, options: TextOptions::default() };
        let drawn = |name: &str, font: &str, style: &SpecimenStyle| {
            let path = dir.path().join(font);
            std::fs::write(&path, &FontDefinitions::default().font_data[font].font).unwrap();
            Specimen::of_name(Purpose::Diff, Some(&Face { family: name.into(), path, index: 0 }), style)
        };
        let size = |name, font, style: &SpecimenStyle| {
            let Specimen { image, offset } = drawn(name, font, style).unwrap_or_else(|| panic!("{name} in {font}"));
            assert!(offset.y < 0.0 && offset.y * 2.0 + image.height() as f32 >= 0.0, "{name} is not on its baseline");
            assert!(image.pixels.iter().any(|pixel| pixel.a() > 200) && image.pixels.iter().any(|pixel| pixel.a() == 0));
            image.size
        };
        let [fixed, proportional] = ["Hack", "Ubuntu-Light"].map(|font| size("lililili", font, &style)[0]);
        assert!(fixed > 2 * proportional, "{fixed} and {proportional} pixels wide");
        // A long name is drawn smaller, and not cut off.
        let narrow = SpecimenStyle { max_width: 40.0, ..style };
        let [whole, small] = [&style, &narrow].map(|style| size("lililili", "Hack", style));
        assert!(small[0] <= 80 && small[0] > 70 && small[1] < whole[1], "{small:?} instead of {whole:?}");
        // What a font lacks would be a box, which is no help in reading its name.
        assert!(drawn("日本語", "Hack", &style).is_none());

        for purpose in [Purpose::Interface, Purpose::Diff] {
            assert!(Specimen::of_name(purpose, None, &style).is_some(), "{}", purpose.name_of(None));
        }
        let missing = Face { family: "Gone".into(), path: dir.path().join("gone"), index: 0 };
        assert!(Specimen::of_name(Purpose::Diff, Some(&missing), &style).is_none());
    }

    /// Nothing here may panic on a machine's real font collection, and a face we
    /// offer in the picker has to be one we can actually install.
    #[test]
    fn scanned_families_are_loadable_and_use_normal_faces() {
        let mut db = fontdb::Database::new();
        db.load_system_fonts();
        let found = scan_from_db(&db);
        for family in &found {
            let face = db
                .faces()
                .find(|face| {
                    matches!(&face.source, fontdb::Source::File(path) if path == &family.regular.path)
                        && face.index == family.regular.index
                })
                .unwrap_or_else(|| panic!("could not find the selected face for {}", family.name()));
            assert_eq!(
                face.style,
                fontdb::Style::Normal,
                "offered an italic or oblique face as the regular face for {}",
                family.name()
            );
        }
        for family in found.iter().take(40) {
            assert!(
                load(&family.regular).is_some(),
                "offered {} but could not load {}",
                family.name(),
                family.regular.path.display()
            );
        }
    }

    #[test]
    fn mono_font_has_no_ui_opsz_override_and_default_ui_face_has_readable_name() {
        let dir = tempfile::tempdir().unwrap();
        let mono_face = a_font_file(&dir, "mono.ttf");
        let defs = FontSet {
            ui: None,
            ui_strong: None,
            mono: Some(mono_face),
            tab_width: 8,
        }
        .definitions();
        let mono_data = defs.font_data.get(MONO).expect("mono font installed");
        assert_eq!(
            mono_data.tweak.coords,
            egui::FontTweak::default().coords,
            "mono font must not carry UI optical-size variation coords"
        );
        if let Some(default) = default_ui_face() {
            assert!(!default.family.starts_with('.'), "default UI face name should be human-readable: {}", default.family);
            let mut db = fontdb::Database::new();
            db.load_font_file(&default.path).ok();
            if let Some(face) = db.faces().next() {
                let name = preferred_family_name(face).unwrap_or_default();
                assert!(!name.starts_with('.'), "preferred_family_name returned internal name: {name:?}");
            }
        }
    }
}
