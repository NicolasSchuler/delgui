//! What survives a restart.
//!
//! Panel *contents* deliberately do not. The app exists partly so that text you
//! would not paste into a web diff can still be diffed, and writing that text to
//! `~/Library/Application Support` on a 30-second autosave timer would quietly
//! undo the whole point. Only preferences are stored.

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::fs::{self, File};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

use delgui_core::delta::{Granularity, Whitespace};
use ron::value::RawValue;
use serde::de::{MapAccess, Visitor};
use serde::{Deserialize, Deserializer as _, Serialize};

use crate::fonts::{Face, FontSet};

/// serde cannot derive impls for a type from another crate, and `delgui-core`
/// has no business depending on serde: how the GUI persists a preference is not
/// a fact about invoking delta. This is serde's own answer -- a local definition
/// it generates the impls from -- and it keeps one enum in the API.
#[derive(Serialize, Deserialize)]
#[serde(remote = "Whitespace")]
enum WhitespaceDef {
    Exact,
    Amount,
    All,
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "Granularity")]
enum GranularityDef {
    Character,
    Word,
    Line,
}

/// The labels the drawer offers, in the order it offers them: finest first, so
/// the row reads as a scale.
pub const GRANULARITIES: [(Granularity, &str); 3] = [
    (Granularity::Character, "Characters"),
    (Granularity::Word, "Words"),
    (Granularity::Line, "Whole lines"),
];

/// The same for what counts as a difference in whitespace, strictest first.
pub const WHITESPACE: [(Whitespace, &str); 3] = [
    (Whitespace::Exact, "Exact"),
    (Whitespace::Amount, "Ignore amount"),
    (Whitespace::All, "Ignore all"),
];

/// How much unchanged text each difference is shown with.
///
/// `Whole` is what "show me the file, with the differences marked" means; it reaches
/// git as a context width large enough to cover any file the app will open, and
/// `MAX_PANEL_BYTES` is four megabytes.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub enum Context {
    /// Just the changed lines. What merge mode uses, for the same reason.
    Tight,
    #[default]
    Normal,
    Whole,
}

impl Context {
    pub const ALL: [Self; 3] = [Self::Tight, Self::Normal, Self::Whole];

    pub fn label(self) -> &'static str {
        match self {
            Self::Tight => "Differences only",
            Self::Normal => "Some context",
            Self::Whole => "Whole file",
        }
    }

    pub fn lines(self) -> u32 {
        match self {
            Self::Tight => 0,
            Self::Normal => 3,
            Self::Whole => crate::app::MAX_PANEL_BYTES as u32,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub enum ThemeChoice {
    /// Follow the OS. egui learns this from winit at startup and updates live
    /// when the system appearance changes.
    #[default]
    System,
    Light,
    Dark,
}

impl ThemeChoice {
    pub fn preference(self) -> egui::ThemePreference {
        match self {
            Self::System => egui::ThemePreference::System,
            Self::Light => egui::ThemePreference::Light,
            Self::Dark => egui::ThemePreference::Dark,
        }
    }

    pub const ALL: [Self; 3] = [Self::System, Self::Light, Self::Dark];

    pub fn label(self) -> &'static str {
        match self {
            Self::System => "System",
            Self::Light => "Light",
            Self::Dark => "Dark",
        }
    }
}

/// Where the result being built sits relative to the diff.
///
/// Bottom is what kdiff3 and VS Code's merge editor do, and it costs the diff no
/// width -- which matters, since delta lays out against a column count and a
/// side-by-side diff is the widest thing in the window. On a wide screen that
/// trade is the wrong way round: horizontal space is what there is most of, and
/// a full-height column shows far more of the result at once. Hence a choice
/// rather than a default.
///
/// `Left` puts it under the same half of the diff its own text appears in -- the
/// result is the left column of every comparison while it is being built -- so a
/// take lands twice within one eye movement.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub enum ResultPlacement {
    #[default]
    Bottom,
    Left,
    Right,
}

impl ResultPlacement {
    pub const ALL: [Self; 3] = [Self::Bottom, Self::Left, Self::Right];

    pub fn label(self) -> &'static str {
        match self {
            Self::Bottom => "Bottom",
            Self::Left => "Left",
            Self::Right => "Right",
        }
    }
}

/// Sizes are clamped on the way in as well as in the UI: a hand-edited
/// `app.ron` should not be able to produce a window with 2pt text and no way
/// back to the control that fixes it.
pub const UI_PT: std::ops::RangeInclusive<f32> = 10.0..=20.0;
pub const MONO_PT: std::ops::RangeInclusive<f32> = 9.0..=24.0;
pub const DEFAULT_UI_PT: f32 = 13.0;
const DEFAULT_MONO_PT: f32 = 12.5;

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub theme: ThemeChoice,
    pub ui_font: Option<Face>,
    /// A separately-designed heavier cut, when the family ships one. Absent for
    /// variable fonts, where the weight comes from the `wght` axis instead.
    pub ui_font_strong: Option<Face>,
    pub mono_font: Option<Face>,
    pub ui_pt: f32,
    pub mono_pt: f32,

    // delta rendering options worth remembering. Re-picking a syntax theme on
    // every launch is the opposite of "it respects your configuration".
    pub side_by_side: bool,
    pub line_numbers: bool,
    pub wrap: bool,
    pub hunk_headers: bool,
    pub context: Context,
    #[serde(with = "WhitespaceDef")]
    pub whitespace: Whitespace,
    /// How much of a changed line is picked out inside it.
    #[serde(with = "GranularityDef")]
    pub granularity: Granularity,
    pub ignore_blank_lines: bool,
    pub ignore_cr_at_eol: bool,
    /// Empty rather than absent when unset: a text field the user cleared and a
    /// field they never touched are the same state, and `Option<String>` invites
    /// storing `Some("")`, which git reads as "every line matches".
    pub ignore_matching: String,
    pub syntax_theme: Option<String>,
    pub inherit_gitconfig: bool,
    /// Explicit feature selection. `None` is a pre-feature-settings migration
    /// state that seeds from the active gitconfig once; `Some([])` remembers
    /// that the user deliberately disabled every feature.
    pub features: Option<Vec<String>>,
    /// Whether the settings drawer was open. An inspector you left open should
    /// still be open next time.
    pub settings_open: bool,
    pub result_placement: ResultPlacement,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: ThemeChoice::default(),
            ui_font: crate::fonts::default_ui_face(),
            ui_font_strong: None,
            mono_font: None,
            ui_pt: DEFAULT_UI_PT,
            mono_pt: DEFAULT_MONO_PT,
            side_by_side: true,
            line_numbers: true,
            wrap: true,
            // Off by default for the same reason `--file-style=omit` is passed:
            // there is exactly one "file" in a two-buffer comparison and the app
            // draws its own headers, so delta's boxed `1:` above the diff is a
            // decoration for a fact already on screen. Available in Settings for
            // long multi-hunk diffs, where it earns its place.
            hunk_headers: false,
            context: Context::default(),
            whitespace: Whitespace::Exact,
            // The finest delta can draw. A one-character difference -- a `<`
            // that became a `<=`, an `i` in an identifier -- is the one a reader
            // is most likely to miss, and word granularity hides it inside a
            // marked word that looks the same as its neighbour.
            granularity: Granularity::Character,
            ignore_blank_lines: false,
            ignore_cr_at_eol: false,
            ignore_matching: String::new(),
            syntax_theme: None,
            inherit_gitconfig: true,
            features: None,
            settings_open: false,
            result_placement: ResultPlacement::default(),
        }
    }
}

impl Settings {
    /// The fonts these choices ask for, with a tab as wide as `tab_width` columns.
    pub fn font_set(&self, tab_width: usize) -> FontSet {
        FontSet {
            ui: self.ui_font.clone(),
            ui_strong: self.ui_font_strong.clone(),
            mono: self.mono_font.clone(),
            tab_width,
        }
    }

    /// Text sizes inside the range the sliders offer.
    fn with_usable_sizes(mut self) -> Self {
        // `f32::clamp` leaves NaN as NaN. Egui then receives a non-finite font
        // size and can poison layout coordinates, so repair non-finite values
        // to the documented defaults before applying the user-facing range.
        if !self.ui_pt.is_finite() {
            self.ui_pt = DEFAULT_UI_PT;
        }
        if !self.mono_pt.is_finite() {
            self.mono_pt = DEFAULT_MONO_PT;
        }
        self.ui_pt = self.ui_pt.clamp(*UI_PT.start(), *UI_PT.end());
        self.mono_pt = self.mono_pt.clamp(*MONO_PT.start(), *MONO_PT.end());
        self
    }

    /// `#[serde(default)]` fills in fields a newer build added, but it cannot
    /// repair a value that is merely absurd.
    pub fn sanitised(self) -> Self {
        let mut this = self.with_usable_sizes();
        // A font can be uninstalled, or the settings file carried to another
        // machine. Dropping the choice is better than drawing nothing.
        if this
            .ui_font
            .as_ref()
            .is_some_and(|f| crate::fonts::load(f).is_none())
        {
            this.ui_font = crate::fonts::default_ui_face();
            this.ui_font_strong = None;
        }
        if this
            .ui_font_strong
            .as_ref()
            .is_some_and(|f| crate::fonts::load(f).is_none())
        {
            this.ui_font_strong = None;
        }
        if this
            .mono_font
            .as_ref()
            .is_some_and(|f| crate::fonts::load(f).is_none())
        {
            this.mono_font = None;
        }
        this
    }

    /// Drop a persisted syntax theme that the current delta no longer offers.
    ///
    /// The catalog comes from `Delta::syntax_themes`, which is only available
    /// after settings have been loaded. Call this once at app construction,
    /// before copying `syntax_theme` into delta's render options. The return
    /// value says whether the persisted selection changed.
    pub fn sanitise_syntax_theme(&mut self, available: &[(String, bool)]) -> bool {
        let valid = self
            .syntax_theme
            .as_ref()
            .is_none_or(|selected| available.iter().any(|(name, _)| name == selected));
        if valid {
            return false;
        }
        self.syntax_theme = None;
        true
    }

    /// These settings with the default for everything that the Settings drawer shows.
    ///
    /// Named in full rather than with `..`: a new setting does not compile until it
    /// is on one side or the other.
    pub fn reset(&self) -> Self {
        let Self {
            // On the toolbar, in the result's own menu, and whether the drawer is there.
            side_by_side, line_numbers, wrap, result_placement, settings_open,
            // In the drawer.
            theme: _, ui_font: _, ui_font_strong: _, mono_font: _, ui_pt: _, mono_pt: _, syntax_theme: _,
            context: _, whitespace: _, ignore_blank_lines: _, ignore_cr_at_eol: _, ignore_matching: _,
            granularity: _, hunk_headers: _, inherit_gitconfig: _, features: _,
        } = *self;
        Self { side_by_side, line_numbers, wrap, result_placement, settings_open, ..Self::default() }
    }

    /// What the window calls each preference that is another one in `other`.
    pub fn differences(&self, other: &Self) -> Vec<&'static str> {
        let (ours, theirs) = (Fields::of(self).unwrap_or_default(), Fields::of(other).unwrap_or_default());
        names_of(|field| ours.0.get(field) != theirs.0.get(field))
    }

    /// These settings with the choices made between `before` and `after`.
    pub fn with_changes(&self, before: &Self, after: &Self) -> io::Result<Self> {
        let mut fields = Fields::of(self)?;
        fields.change(&Fields::of(before)?, &Fields::of(after)?);
        Ok(fields.settings().0)
    }

    /// Read the saved preferences and repair what cannot be used the way it is.
    pub fn load(file: Option<&Path>) -> Loaded {
        let mut notices = Vec::new();
        let original = file.map_or_else(Self::default, |file| Self::read(file, &mut notices));
        let (ui_pt, mono_pt) = (original.ui_pt, original.mono_pt);
        let settings = original.clone().sanitised();
        // `!=` and not a range test, so that a NaN -- which equals nothing,
        // itself included -- is reported as well.
        if settings.ui_pt != ui_pt || settings.mono_pt != mono_pt {
            notices.push(format!(
                "The saved text sizes were outside the supported range, so the interface \
                 size is now {} pt and the diff size {} pt.",
                settings.ui_pt, settings.mono_pt
            ));
        }
        for (part, saved, used) in [
            ("interface", &original.ui_font, &settings.ui_font),
            ("diff", &original.mono_font, &settings.mono_font),
        ] {
            if let Some(font) = saved.as_ref().filter(|_| saved != used) {
                notices.push(format!(
                    "The {part} font {} can no longer be read, so delgui went back to its default font.",
                    font.family
                ));
            }
        }
        Loaded { settings, original, notices }
    }

    /// What `file` holds, with the default for everything it does not. One value
    /// that cannot be read leaves only its own preference at the default.
    fn read(file: &Path, notices: &mut Vec<String>) -> Self {
        let profile = match Profile::read(file) {
            Ok(profile) => profile,
            Err(error) => {
                notices.push(format!(
                    "The saved preferences could not be read ({error}), so delgui started \
                     with its defaults."
                ));
                return Self::default();
            }
        };
        let (settings, unread) = profile.saved.settings();
        notices.extend(if profile.intact { unread_notice(&unread) } else { Some(settings.replace_damaged(file, &profile)) });
        settings
    }

    /// Put what could be read of a damaged file in its place, or every window from
    /// now on would report it again. Returns what to say about it.
    fn replace_damaged(&self, file: &Path, damaged: &Profile) -> String {
        let outcome = if damaged.saved.0.is_empty() {
            "The saved preferences could not be read, so delgui started with its defaults."
        } else {
            "Part of the saved preferences could not be read, so check your settings."
        };
        match backup_profile(file, &damaged.bytes) {
            Ok(copy) => {
                // If this fails, the first save tries again.
                let _ = self.save_to(file, self);
                format!("{outcome} The unreadable file was kept as {}.", copy.display())
            }
            Err(error) => format!(
                "{outcome} Saving will leave the original in place unless a backup can be made ({error})."
            ),
        }
    }

    /// Save under a profile-wide lock. The lock file stays in place: locking
    /// the preferences file itself would lock the inode the rename replaces.
    ///
    /// Each window used to write its whole view on exit, so of two windows the
    /// one closed last put back every preference the other had changed. Only
    /// what this window changed is written now. `last_saved` is this session's
    /// own previous write -- or what it loaded -- and not the file: a field
    /// counts as changed here only if this window changed it.
    pub fn save_to(&self, file: &Path, last_saved: &Self) -> io::Result<()> {
        fs::create_dir_all(profile_dir(file))?;
        let lock = File::options().create(true).truncate(false).read(true).write(true)
            .open(file.with_extension("lock"))?;
        acquire_lock(&lock, std::time::Duration::from_secs(1))?;

        let Profile { bytes, mut values, saved, intact } = Profile::read(file)?;
        let mut fields = saved.clone();
        fields.change(&Fields::of(last_saved)?, &Fields::of(self)?);
        // A value only another version can read is replaced once a new one was
        // chosen, and not before there is a copy of it.
        let (_, unread) = saved.settings();
        if !intact || unread.0.keys().any(|name| fields.0.get(name) != saved.0.get(name)) {
            backup_profile(file, &bytes)?;
        }
        values.insert(eframe::APP_KEY.into(), fields.to_string());
        write_profile(file, &to_ron(&values)?)
    }
}

type Store = HashMap<String, String>;

/// What the preferences file holds.
struct Profile {
    bytes: Vec<u8>,
    /// What eframe kept in the same file up to delgui 0.2.
    values: Store,
    saved: Fields,
    /// Whether all of `bytes` made sense, so that nothing is lost with them.
    intact: bool,
}

impl Profile {
    fn read(file: &Path) -> io::Result<Self> {
        let bytes = read_if_present(file)?.unwrap_or_default();
        // An empty file is what a write that was cut short leaves of an older
        // version's. There is nothing in it to report or to keep.
        let store = if bytes.trim_ascii().is_empty() { Ok(Store::new()) } else { ron::de::from_bytes::<Store>(&bytes) };
        let Ok(mut values) = store else {
            // Cut short, or with a quote too many. The preferences in it are
            // text all the same, with a backslash before each of their quotes.
            let text = String::from_utf8_lossy(&bytes).replace("\\\"", "\"").replace(r"\\", r"\");
            let (saved, _) = Fields::read(&text);
            return Ok(Self { bytes, values: Store::new(), saved, intact: false });
        };
        let (saved, intact) = if let Some(text) = values.remove(eframe::APP_KEY) {
            Fields::read(&text)
        } else if let Some(name) = values
            .keys()
            .filter(|name| !["window", "egui"].contains(&name.as_str()))
            .min()
            .cloned()
        {
            // An entry that is not eframe's either is ours, with a slip in its name.
            (Fields::read(&values.remove(&name).unwrap_or_default()).0, false)
        } else {
            (Fields::default(), true)
        };
        Ok(Self { bytes, values, saved, intact })
    }
}

/// What the window calls each preference, for sentences about them: first what
/// the Settings drawer shows, in its order.
const NAMES: [(&str, &str); 21] = [
    ("theme", "App theme"),
    ("ui_font", "Interface font"),
    ("ui_font_strong", "Interface font"),
    ("ui_pt", "Interface size"),
    ("mono_font", "Diff font"),
    ("mono_pt", "Diff size"),
    ("syntax_theme", "Syntax theme"),
    ("context", "Show"),
    ("whitespace", "Whitespace"),
    ("ignore_blank_lines", "Ignore blank lines"),
    ("ignore_cr_at_eol", "Ignore Windows line endings"),
    ("ignore_matching", "Ignore lines matching"),
    ("granularity", "Highlight"),
    ("hunk_headers", "Hunk headers"),
    ("inherit_gitconfig", "Use my [delta] gitconfig"),
    ("features", "Features from your gitconfig"),
    ("side_by_side", "Side by side"),
    ("line_numbers", "Numbers"),
    ("wrap", "Wrap"),
    ("result_placement", "Place of the result"),
    ("settings_open", "Settings drawer"),
];

fn names_of(is_meant: impl Fn(&str) -> bool) -> Vec<&'static str> {
    let mut names: Vec<_> = NAMES.iter().filter(|(field, _)| is_meant(field)).map(|(_, name)| *name).collect();
    // The two cuts of the interface font are one choice.
    names.dedup();
    names
}

/// Preferences field by field, each with its value the way it was written.
///
/// A newer version can save a value this one does not know, and a hand edit can
/// have a slip in it. So each field is understood by itself, and one that is not
/// costs no other and goes back into the file as it came.
#[derive(Clone, Default)]
struct Fields(BTreeMap<String, Box<RawValue>>);

impl Fields {
    fn of(settings: &Settings) -> io::Result<Self> {
        Ok(Self::read(&to_ron(settings)?).0)
    }

    /// Take saved preferences apart, and say whether they were in order to the end.
    fn read(text: &str) -> (Self, bool) {
        let mut fields = Self::default();
        let in_order = ron::Deserializer::from_str(text).is_ok_and(|mut ron| {
            ron.deserialize_struct("Settings", &[], &mut fields).and_then(|()| ron.end()).is_ok()
        });
        if in_order { (fields, true) } else { (Self::salvage(text), false) }
    }

    /// What a damaged text still says: every preference with a value behind its
    /// name that can be read.
    ///
    /// A quote or a bracket that is missing makes one value swallow those behind
    /// it. So it counts only if it ends where a value has to end, and otherwise
    /// this goes on right behind its name. Complete comments and valid unknown
    /// fields (such as a newer version's nested struct) are skipped whole so
    /// names inside them are not mistaken for top-level settings.
    fn salvage(mut text: &str) -> Self {
        let mut fields = Self::default();
        while !text.is_empty() {
            let trimmed = skip_closed_comments(text);
            if let Some(after_unknown) = skip_valid_unknown_field(trimmed) {
                text = after_unknown;
                continue;
            }
            let Some((name, behind)) = next_name(trimmed) else {
                break;
            };
            text = behind;
            if let Ok(mut ron) = ron::Deserializer::from_str(behind)
                && let Ok(value) = Box::<RawValue>::deserialize(&mut ron)
                && ron.remainder().trim_start().starts_with([',', ')'])
                && is_readable(name, &value)
            {
                fields.0.entry(name.to_owned()).or_insert(value);
                text = ron.remainder();
            }
        }
        fields
    }

    /// The settings these make, with the default for every field that this
    /// version cannot read, and those fields.
    fn settings(&self) -> (Settings, Self) {
        let (read, unread) = self.0.clone().into_iter().partition(|(name, value)| is_readable(name, value));
        // What can be read one by one can be read together.
        (ron::from_str(&Self(read).to_string()).unwrap_or_default(), Self(unread))
    }

    /// Make the changes here that lead from `before` to `after`, and fill in what
    /// is missing.
    fn change(&mut self, before: &Self, after: &Self) {
        let changed = |name: &str| before.0.get(name) != after.0.get(name);
        for (name, value) in &after.0 {
            // The picker chooses these together. Mixing families across windows
            // can pair one window's regular face with another window's bold face.
            const FAMILY: [&str; 2] = ["ui_font", "ui_font_strong"];
            let ours = if FAMILY.contains(&name.as_str()) { FAMILY.into_iter().any(changed) } else { changed(name) };
            if ours || !self.0.contains_key(name) {
                self.0.insert(name.clone(), value.clone());
            }
        }
    }
}

/// Format a RON struct field name, adding `r#` whenever RON requires a raw
/// identifier (such as hyphens or a leading digit).
fn field_key(name: &str) -> String {
    let mut chars = name.chars();
    let plain = chars.next().is_some_and(|c| c == '_' || c.is_ascii_alphabetic())
        && chars.all(|c| c == '_' || c.is_ascii_alphanumeric());
    if plain { name.to_owned() } else { format!("r#{name}") }
}

/// As ron, the way the preferences are saved.
impl fmt::Display for Fields {
    fn fmt(&self, out: &mut fmt::Formatter) -> fmt::Result {
        let fields: Vec<_> = self
            .0
            .iter()
            .map(|(name, value)| format!("{}:{value}", field_key(name)))
            .collect();
        write!(out, "({})", fields.join(","))
    }
}

impl<'de> Visitor<'de> for &mut Fields {
    type Value = ();

    fn expecting(&self, out: &mut fmt::Formatter) -> fmt::Result {
        out.write_str("saved preferences")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
        while let Some((name, value)) = map.next_entry()? {
            self.0.entry(name).or_insert(value);
        }
        Ok(())
    }
}

/// Whether this version can use `value` for the preference `name`. It has nothing
/// against a name that it does not know.
fn is_readable(name: &str, value: &RawValue) -> bool {
    ron::from_str::<Settings>(&format!("({}:{value})", field_key(name))).is_ok()
}

/// Skip whitespace, leading delimiters, and *properly closed* RON comments.
/// An unclosed comment (such as `// none` inside a single-line damaged file) is
/// left intact so salvage can still recover fields written after it.
fn skip_closed_comments(mut text: &str) -> &str {
    loop {
        text = text.trim_start();
        if let Some(rest) = text.strip_prefix("//") {
            if let Some(nl) = rest.find('\n') {
                text = &rest[nl + 1..];
                continue;
            }
            break;
        }
        if let Some(rest) = text.strip_prefix("/*") {
            let mut depth = 1usize;
            let bytes = rest.as_bytes();
            let mut i = 0;
            while i + 1 < bytes.len() && depth > 0 {
                if bytes[i] == b'/' && bytes[i + 1] == b'*' {
                    depth += 1;
                    i += 2;
                } else if bytes[i] == b'*' && bytes[i + 1] == b'/' {
                    depth -= 1;
                    i += 2;
                } else {
                    i += 1;
                }
            }
            if depth == 0 {
                text = &rest[i..];
                continue;
            }
            break;
        }
        break;
    }
    text
}

/// If `text` starts at a top-level unknown field with a complete valid RON
/// value (e.g. `minimap:(theme:Light),`), skip past it so salvage never reads
/// nested keys from inside it.
fn skip_valid_unknown_field(text: &str) -> Option<&str> {
    let trimmed = text.trim_start_matches([' ', '\t', '\r', '\n', '(', ',']);
    let trimmed = skip_closed_comments(trimmed);
    let rest = trimmed.strip_prefix("r#").unwrap_or(trimmed);
    let end = rest
        .find(|c: char| !(c == '_' || c == '-' || c.is_ascii_alphanumeric()))
        .unwrap_or(rest.len());
    if end == 0 {
        return None;
    }
    let ident = &rest[..end];
    if NAMES.iter().any(|(known, _)| *known == ident) {
        return None;
    }
    let after_colon = rest[end..].trim_start().strip_prefix(':')?;
    let mut ron = ron::Deserializer::from_str(after_colon).ok()?;
    let _value = Box::<RawValue>::deserialize(&mut ron).ok()?;
    let rem = ron.remainder();
    rem.trim_start().starts_with([',', ')']).then_some(rem)
}

/// The next name of a preference in `text`, and what is behind its colon.
fn next_name(text: &str) -> Option<(&'static str, &str)> {
    let value = |name: &str, at: usize| {
        let whole = !text[..at].ends_with(|c: char| c == '_' || c.is_alphanumeric());
        text[at + name.len()..].trim_start().strip_prefix(':').filter(|_| whole)
    };
    NAMES.iter()
        .filter_map(|(name, _)| Some((*name, text.match_indices(name).find_map(|(at, _)| value(name, at))?)))
        .max_by_key(|(_, behind)| behind.len())
}

/// What to say about saved values that this version cannot read.
fn unread_notice(unread: &Fields) -> Option<String> {
    let names = names_of(|field| unread.0.contains_key(field));
    let quoted = names.iter().map(|name| format!("“{name}”")).collect::<Vec<_>>().join(", ");
    match names.len() {
        0 => None,
        1 => Some(format!(
            "This version of delgui cannot read the saved value for {quoted}, so it uses the default \
             until you choose another. Your other settings are not affected."
        )),
        _ => Some(format!(
            "This version of delgui cannot read the saved values for {quoted}, so it uses the defaults \
             until you choose others. Your other settings are not affected."
        )),
    }
}

fn read_if_present(file: &Path) -> io::Result<Option<Vec<u8>>> {
    match fs::read(file) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn profile_dir(file: &Path) -> &Path {
    file.parent().filter(|dir| !dir.as_os_str().is_empty()).unwrap_or(Path::new("."))
}

fn to_ron(value: &impl Serialize) -> io::Result<String> {
    ron::ser::to_string(value).map_err(io::Error::other)
}

fn acquire_lock(lock: &File, timeout: std::time::Duration) -> io::Result<()> {
    let deadline = std::time::Instant::now() + timeout;
    loop {
        match lock.try_lock() {
            Ok(()) => return Ok(()),
            Err(fs::TryLockError::WouldBlock) => {
                if std::time::Instant::now() >= deadline {
                    return Err(io::Error::new(
                        io::ErrorKind::WouldBlock,
                        "another delgui window is holding the preferences lock",
                    ));
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            Err(fs::TryLockError::Error(error)) => return Err(error),
        }
    }
}

/// Resolve symlinks on the profile path so dotfiles links stay links and
/// updates land on their target file.
fn profile_target(file: &Path) -> io::Result<PathBuf> {
    const LINKS: usize = 40;
    let mut target = file.to_owned();
    for _ in 0..=LINKS {
        let Ok(next) = target.read_link() else {
            return Ok(target);
        };
        target = target.parent().unwrap_or(Path::new("")).join(next);
    }
    Err(io::Error::other("preferences path is a symlink loop"))
}

fn write_profile(file: &Path, text: &str) -> io::Result<()> {
    let target = profile_target(file)?;
    let dir = profile_dir(&target);
    fs::create_dir_all(dir)?;
    let mut temp = tempfile::NamedTempFile::new_in(dir)?;
    if let Ok(meta) = fs::symlink_metadata(&target) && meta.is_file() {
        let _ = temp.as_file().set_permissions(meta.permissions());
    }
    temp.write_all(text.as_bytes())?;
    temp.as_file().sync_all()?;
    temp.persist(&target)?;
    Ok(())
}

/// Keep an existing backup if it contains different bytes. Startup and save
/// can both encounter the same damage, so reuse a backup of identical bytes.
fn backup_profile(file: &Path, bytes: &[u8]) -> io::Result<PathBuf> {
    let mut temp = tempfile::NamedTempFile::new_in(profile_dir(file))?;
    temp.write_all(bytes)?;
    temp.as_file().sync_all()?;
    let mut n = 1;
    loop {
        let copy = file.with_file_name(if n == 1 {
            "app.unreadable.ron".into()
        } else {
            format!("app.unreadable.{n}.ron")
        });
        match temp.persist_noclobber(&copy) {
            Ok(_) => return Ok(copy),
            Err(error) if error.error.kind() == io::ErrorKind::AlreadyExists => {
                // A symlink could point back at the damaged profile itself.
                // Replacing that profile would then destroy the only copy.
                if fs::symlink_metadata(&copy).is_ok_and(|metadata| metadata.is_file())
                    && fs::read(&copy).is_ok_and(|saved| saved == bytes)
                {
                    return Ok(copy);
                }
                temp = error.file;
                n += 1;
            }
            Err(error) => return Err(error.error),
        }
    }
}

/// Give eframe its own file. Seed it once from the old shared store to keep
/// the window geometry and egui state across the upgrade.
pub fn window_storage_path(file: &Path) -> PathBuf {
    let window = file.with_file_name("window.ron");
    if !window.exists() && let Err(error) = migrate_window_storage(file, &window) {
        let _ = writeln!(io::stderr(), "delgui: could not migrate the previous window state: {error}");
    }
    window
}

fn migrate_window_storage(file: &Path, window: &Path) -> io::Result<()> {
    let Some(bytes) = read_if_present(file)? else {
        return Ok(());
    };
    let Ok(mut values) = ron::de::from_bytes::<Store>(&bytes) else {
        return Ok(());
    };
    values.remove(eframe::APP_KEY);
    if values.is_empty() {
        return Ok(());
    }
    let mut temp = tempfile::NamedTempFile::new_in(profile_dir(file))?;
    temp.write_all(to_ron(&values)?.as_bytes())?;
    temp.as_file().sync_all()?;
    match temp.persist_noclobber(window) {
        Ok(_) => Ok(()),
        Err(error) if error.error.kind() == io::ErrorKind::AlreadyExists => Ok(()),
        Err(error) => Err(error.error),
    }
}

/// What [`Settings::load`] found.
pub struct Loaded {
    pub settings: Settings,
    /// The values before repairs, used as the baseline for the first save.
    pub original: Settings,
    /// One sentence per thing loading had to change, in the order it found
    /// them. Empty for a file that was used as it was, and for no file at all.
    pub notices: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile(label: &str) -> PathBuf {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir()
            .join(format!("delgui-settings-{label}-{}-{nonce}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn seed_profile(file: &Path, settings: &Settings) {
        seed_text(file, &to_ron(settings).unwrap());
    }

    /// A file with these preferences in it, whether or not they make sense.
    fn seed_text(file: &Path, preferences: &str) {
        let stored = Store::from([(eframe::APP_KEY.to_owned(), preferences.to_owned())]);
        write_profile(file, &to_ron(&stored).unwrap()).unwrap();
    }

    /// The preferences in `file` as an earlier version reads them: all or nothing.
    fn read_strictly(file: &Path) -> Settings {
        let stored: Store = ron::de::from_bytes(&fs::read(file).unwrap()).unwrap();
        ron::from_str(&stored[eframe::APP_KEY]).unwrap()
    }

    fn face(family: &str) -> Face {
        Face { family: family.into(), path: format!("{family}.ttf").into(), index: 0 }
    }

    /// No preference at its default. Every field, so that a new one has to be
    /// added here too.
    fn all_changed() -> Settings {
        let before = Settings::default();
        Settings {
            theme: ThemeChoice::Light, ui_font: Some(face("One")), ui_font_strong: Some(face("One Bold")), mono_font: Some(face("Two")),
            ui_pt: 15.0, mono_pt: 20.0, side_by_side: !before.side_by_side, line_numbers: !before.line_numbers,
            wrap: !before.wrap, hunk_headers: !before.hunk_headers, context: Context::Whole,
            whitespace: Whitespace::All, granularity: Granularity::Line,
            ignore_blank_lines: !before.ignore_blank_lines, ignore_cr_at_eol: !before.ignore_cr_at_eol,
            ignore_matching: r#"^// "\d+", theme: x"#.into(), syntax_theme: Some("Nord".into()),
            inherit_gitconfig: !before.inherit_gitconfig, features: Some(vec!["review".into()]),
            settings_open: !before.settings_open, result_placement: ResultPlacement::Right,
        }
    }

    /// `all_changed` with one field at its default.
    fn all_changed_but(name: &str) -> Settings {
        let mut fields = Fields::of(&all_changed()).unwrap();
        let default = Fields::of(&Settings::default()).unwrap().0.remove(name).unwrap();
        fields.0.insert(name.to_owned(), default);
        ron::from_str(&fields.to_string()).unwrap()
    }

    /// What is said, besides that the fonts of `all_changed` are not installed.
    fn said(loaded: &Loaded) -> Vec<&str> {
        loaded.notices.iter().map(String::as_str).filter(|notice| !notice.contains("can no longer be read")).collect()
    }

    #[test]
    fn unreadable_preferences_are_reported_and_kept_beside_the_new_file() {
        let dir = profile("unreadable");
        let file = dir.join("app.ron");
        let copy = dir.join("app.unreadable.ron");
        let no_preferences = to_ron(&Store::from([
            (eframe::APP_KEY.into(), "no preferences either".into()),
        ])).unwrap();
        for bytes in [b"not a settings file".as_slice(), no_preferences.as_bytes(), b"{\xff}", b"{\"app\":\"(theme:Da"] {
            fs::write(&file, bytes).unwrap();
            let loaded = Settings::load(Some(&file));
            assert_eq!(fs::read(&copy).unwrap(), bytes);
            assert_eq!(loaded.notices.len(), 1, "{:?}", loaded.notices);
            assert!(loaded.notices[0].contains("could not be read"), "{:?}", loaded.notices);
            assert!(loaded.notices[0].contains(&copy.display().to_string()), "{:?}", loaded.notices);
            assert_eq!(loaded.settings, Settings::default().sanitised());
            assert!(Settings::load(Some(&file)).notices.is_empty(), "every later window says it again");
            loaded.settings.save_to(&file, &loaded.original).unwrap();
            assert!(Settings::load(Some(&file)).notices.is_empty());
            assert_eq!(fs::read(&copy).unwrap(), bytes);
            fs::remove_file(&copy).unwrap();
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_occupied_backup_path_gets_a_numbered_copy() {
        let dir = profile("backup-occupied");
        let file = dir.join("app.ron");
        fs::write(&file, b"\xff").unwrap();
        fs::create_dir(dir.join("app.unreadable.ron")).unwrap();
        std::os::unix::fs::symlink(&file, dir.join("app.unreadable.2.ron")).unwrap();
        let loaded = Settings::load(Some(&file));
        let copy = dir.join("app.unreadable.3.ron");
        loaded.settings.save_to(&file, &loaded.original).unwrap();
        assert_eq!(fs::read(&copy).unwrap(), b"\xff");
        assert!(dir.join("app.unreadable.ron").is_dir());
        assert!(dir.join("app.unreadable.2.ron").is_symlink());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn readable_and_absent_preferences_load_without_a_word() {
        let dir = profile("readable");
        let file = dir.join("app.ron");
        assert!(Settings::load(Some(&file)).notices.is_empty());

        let saved = Settings { theme: ThemeChoice::Light, ..Settings::default() };
        seed_profile(&file, &saved);
        let loaded = Settings::load(Some(&file));
        assert!(loaded.notices.is_empty(), "{:?}", loaded.notices);
        assert_eq!(loaded.settings.theme, ThemeChoice::Light);

        write_profile(&file, "{}").unwrap();
        assert!(Settings::load(Some(&file)).notices.is_empty());
        assert!(!dir.join("app.unreadable.ron").exists());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_value_this_version_cannot_read_costs_only_its_own_preference() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("app.ron");
        let saved = to_ron(&all_changed()).unwrap();
        for (name, value) in Fields::of(&all_changed()).unwrap().0 {
            // A word and a shape a newer version may have, and slips of a hand.
            let mut tried = 0;
            for unknown in ["Sepia", "Some(Shade(warmth:3))", "\"text\"", "17.0", "()"] {
                let field = format!("{name}:{unknown}");
                if ron::from_str::<Settings>(&format!("({field})")).is_ok() {
                    continue; // this preference can have that value
                }
                tried += 1;
                assert_eq!(saved.matches(&format!("{name}:{value}")).count(), 1);
                seed_text(&file, &saved.replace(&format!("{name}:{value}"), &field));
                let before = fs::read(&file).unwrap();

                let loaded = Settings::load(Some(&file));
                assert_eq!(loaded.original, all_changed_but(&name), "{field}");
                let label = names_of(|field| field == name)[0];
                let [notice] = said(&loaded)[..] else { panic!("one thing is to be said about {field}: {:?}", loaded.notices) };
                assert!(notice.contains(&format!("“{label}”")), "nothing names {label} for {field}: {notice}");
                assert!(notice.contains("Your other settings are not affected"), "{notice}");
                assert_eq!(fs::read(&file).unwrap(), before, "reading {field} changed the file");
            }
            assert!(tried >= 3, "{name} was tried with {tried} values only");
        }
        assert!(!dir.path().join("app.unreadable.ron").exists(), "nothing was replaced, so there is nothing to keep");
    }

    /// Someone who goes back to an earlier version, and forward again.
    #[test]
    fn what_a_newer_version_saved_stays_in_the_file_until_it_is_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let (file, copy) = (dir.path().join("app.ron"), dir.path().join("app.unreadable.ron"));
        let newer = to_ron(&all_changed()).unwrap()
            .replace("result_placement:Right", "result_placement:Window(2),minimap:(side:Left,width:80),r#tab-stop:4")
            .replace("path:\"Two.ttf\",index:0", "path:\"Two.ttf\",index:0,weight:350");
        seed_text(&file, &newer);
        let at_launch = Settings::load(Some(&file)).original;
        assert_eq!(at_launch, all_changed_but("result_placement"));
        let stored = || Profile::read(&file).unwrap().saved.to_string();

        let themed = Settings { theme: ThemeChoice::Dark, ..at_launch.clone() };
        themed.save_to(&file, &at_launch).unwrap();
        assert!(stored().contains("theme:Dark"), "{}", stored());
        for kept in ["result_placement:Window(2)", "minimap:(side:Left,width:80)", "r#tab-stop:4", "weight:350"] {
            assert!(stored().contains(kept), "{kept} is gone from {}", stored());
        }
        assert!(!copy.exists());

        let whole = fs::read(&file).unwrap();
        let placed = Settings { result_placement: ResultPlacement::Left, ..themed.clone() };
        placed.save_to(&file, &themed).unwrap();
        assert!(stored().contains("result_placement:Left"), "{}", stored());
        assert!(stored().contains("minimap:(side:Left,width:80)"), "{}", stored());
        assert_eq!(fs::read(&copy).unwrap(), whole, "the value that was replaced is in no file");
        assert_eq!(read_strictly(&file), placed, "an earlier version cannot read this file");
    }

    #[test]
    fn a_slip_in_one_value_leaves_the_others_as_they_were() {
        let dir = tempfile::tempdir().unwrap();
        let (file, copy) = (dir.path().join("app.ron"), dir.path().join("app.unreadable.ron"));
        let saved = to_ron(&all_changed()).unwrap();
        for (name, value) in Fields::of(&all_changed()).unwrap().0 {
            // A decimal comma, a path without quotes, a missing comma, and brackets,
            // quotes and comments that do not end.
            for slip in ["17,5", "Some(/Library/Fonts/A.ttf)", "Some thing", "Some((family:\"A\")", "\"text", "// none"] {
                seed_text(&file, &saved.replace(&format!("{name}:{value}"), &format!("{name}:{slip}")));
                let damaged = fs::read(&file).unwrap();

                let loaded = Settings::load(Some(&file));
                // The part of a slip that makes sense by itself is used.
                let kept = Settings { ui_pt: loaded.original.ui_pt, mono_pt: loaded.original.mono_pt, ..all_changed_but(&name) };
                assert_eq!(loaded.original, if name.ends_with("_pt") { kept } else { all_changed_but(&name) }, "{name}:{slip}");
                let said = loaded.notices.iter().find(|notice| notice.starts_with("Part of the saved preferences"));
                let said = said.unwrap_or_else(|| panic!("{name}:{slip}: {:?}", loaded.notices));
                assert!(said.contains(&copy.display().to_string()), "{said}");
                assert_eq!(fs::read(&copy).unwrap(), damaged, "{name}:{slip}");

                // Later windows find the file in order, with nothing new in it.
                assert!(Profile::read(&file).unwrap().intact, "{name}:{slip}");
                assert_eq!(Settings::load(Some(&file)).original, loaded.original, "{name}:{slip}");
                fs::remove_file(&copy).unwrap();
            }
        }
    }

    #[test]
    fn preferences_cut_off_anywhere_keep_what_comes_before() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("app.ron");
        let saved = to_ron(&all_changed()).unwrap();
        let (all, defaults) = (Fields::of(&all_changed()).unwrap().0, Fields::of(&Settings::default()).unwrap().0);
        for (name, value) in &all {
            // Half a number is a number too, but not the one that was saved.
            let whole = saved.find(&format!("{name}:{value}")).unwrap();
            seed_text(&file, &saved[..whole + name.len() + 1 + value.get_ron().len() / 2]);
            let expected = all.iter().map(|(other, value)| {
                let before = saved.find(&format!("{other}:{value}")).unwrap() < whole;
                (other.clone(), if before { value } else { &defaults[other] }.clone())
            });
            let expected = Fields(expected.collect()).settings().0;
            assert_eq!(Settings::load(Some(&file)).original, expected, "cut in the middle of {name}");
        }
    }

    /// Someone typed a quote without the backslash that belongs before it, or an
    /// earlier version was stopped while it wrote.
    #[test]
    fn a_file_damaged_as_a_whole_still_gives_back_its_preferences() {
        let dir = tempfile::tempdir().unwrap();
        let (file, copy) = (dir.path().join("app.ron"), dir.path().join("app.unreadable.ron"));
        seed_text(&file, &to_ron(&all_changed()).unwrap());
        let whole = fs::read_to_string(&file).unwrap();
        for (damaged, expected) in [
            (whole.replacen(r#"\"Nord\""#, r#""Nord""#, 1), all_changed()),
            // The name that all of them are filed under.
            (whole.replacen(r#""app""#, r#""ap""#, 1), all_changed()),
            (whole[..whole.find("context:").unwrap()].to_owned(), Settings {
                context: Context::default(), whitespace: Whitespace::default(), granularity: Granularity::default(),
                ignore_blank_lines: false, ignore_cr_at_eol: false, ignore_matching: String::new(), syntax_theme: None,
                inherit_gitconfig: true, features: None, settings_open: false,
                result_placement: ResultPlacement::default(), ..all_changed()
            }),
        ] {
            fs::write(&file, &damaged).unwrap();
            let loaded = Settings::load(Some(&file));
            assert_eq!(loaded.original, expected, "{damaged}");
            assert!(loaded.notices[0].starts_with("Part of the saved preferences"), "{:?}", loaded.notices);
            assert_eq!(fs::read_to_string(&copy).unwrap(), damaged);
            assert_eq!(read_strictly(&file), expected, "{damaged}");
            fs::remove_file(&copy).unwrap();
        }
    }

    /// A write that was cut short leaves an empty one, and so does a full disk.
    #[test]
    fn a_file_without_preferences_is_like_no_file_at_all() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("app.ron");
        for nothing_of_ours in ["", " \n", r#"{"window":"(fullscreen:false)","egui":"(options:(zoom_factor:1.0))"}"#] {
            fs::write(&file, nothing_of_ours).unwrap();
            let loaded = Settings::load(Some(&file));
            assert_eq!(loaded.original, Settings::default());
            assert!(loaded.notices.is_empty(), "{:?}", loaded.notices);
            let ours = Settings { mono_pt: 20.0, ..loaded.original.clone() };
            ours.save_to(&file, &loaded.original).unwrap();
            assert_eq!(read_strictly(&file), ours);
        }
        assert!(!dir.path().join("app.unreadable.ron").exists());
    }

    /// Written out, because these are what people have on their disks.
    #[test]
    fn files_of_earlier_versions_keep_every_choice() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("app.ron");
        const PREFERENCES: &str = r#"(theme:Light,ui_font:Some((family:\"One\",path:\"One.ttf\",index:0)),ui_font_strong:Some((family:\"One Bold\",path:\"One Bold.ttf\",index:0)),mono_font:Some((family:\"Two\",path:\"Two.ttf\",index:0)),ui_pt:15.0,mono_pt:20.0,side_by_side:false,line_numbers:false,wrap:false,hunk_headers:true,context:Whole,whitespace:All,granularity:Line,ignore_blank_lines:true,ignore_cr_at_eol:true,ignore_matching:\"^// \\\"\\\\d+\\\", theme: x\",syntax_theme:Some(\"Nord\"),inherit_gitconfig:false,features:Some([\"review\"]),settings_open:true,result_placement:Right)"#;
        for (version, text) in [
            // With eframe's own entries, one to a line.
            ("0.2", format!("{{\n    \"window\": \"(fullscreen:false,maximized:false)\",\n    \"app\": \"{PREFERENCES}\",\n    \"egui\": \"(options:(theme_preference:Dark))\",\n}}")),
            ("0.3", format!("{{\"app\":\"{PREFERENCES}\"}}")),
        ] {
            fs::write(&file, &text).unwrap();
            let loaded = Settings::load(Some(&file));
            assert_eq!(loaded.original, all_changed(), "{version}");
            assert_eq!(fs::read_to_string(&file).unwrap(), text, "{version}");
            assert!(said(&loaded).is_empty(), "{version}: {:?}", loaded.notices);
            assert!(!dir.path().join("app.unreadable.ron").exists(), "{version}");
        }
    }

    /// A variant without its place in the list compiles, and cannot be chosen.
    #[test]
    fn the_lists_of_choices_have_every_value() {
        fn listed<T: std::fmt::Debug>(values: impl IntoIterator<Item = T>) -> Vec<String> {
            values.into_iter().map(|value| format!("{value:?}")).collect()
        }
        for (field, listed) in [
            ("theme", listed(ThemeChoice::ALL)),
            ("context", listed(Context::ALL)),
            ("result_placement", listed(ResultPlacement::ALL)),
            ("granularity", listed(GRANULARITIES.map(|(value, _)| value))),
            ("whitespace", listed(WHITESPACE.map(|(value, _)| value))),
        ] {
            // The reader names what it would have understood.
            let error = ron::from_str::<Settings>(&format!("({field}:Nothing)")).unwrap_err().code;
            let ron::Error::NoSuchEnumVariant { expected, .. } = error else { panic!("{field}: {error:?}") };
            assert_eq!(listed, expected, "{field}");
        }
    }

    #[test]
    fn every_preference_has_a_name_to_say() {
        let mut named: Vec<_> = NAMES.iter().map(|(field, _)| (*field).to_owned()).collect();
        named.sort_unstable();
        assert_eq!(named, Vec::from_iter(Fields::of(&Settings::default()).unwrap().0.into_keys()));
    }

    #[test]
    fn clamped_sizes_are_said_with_the_sizes_now_in_use() {
        let dir = profile("sizes");
        let file = dir.join("app.ron");
        let saved = Settings { ui_pt: 2.0, mono_pt: 200.0, ..Settings::default() };
        seed_profile(&file, &saved);
        let loaded = Settings::load(Some(&file));
        assert_eq!((loaded.settings.ui_pt, loaded.settings.mono_pt), (10.0, 24.0));
        assert_eq!(loaded.notices.len(), 1, "{:?}", loaded.notices);
        assert!(loaded.notices[0].contains("10 pt") && loaded.notices[0].contains("24 pt"));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn window_state_is_migrated_even_if_the_preferences_entry_is_corrupt() {
        let dir = profile("window-state");
        let file = dir.join("app.ron");
        let values = Store::from([
            (eframe::APP_KEY.into(), "(theme:".into()),
            ("window".into(), "saved window geometry".into()),
        ]);
        write_profile(&file, &to_ron(&values).unwrap()).unwrap();
        let window_file = window_storage_path(&file);
        let window: Store = ron::de::from_bytes(&fs::read(&window_file).unwrap()).unwrap();
        assert_eq!(window, Store::from([("window".into(), "saved window geometry".into())]));
        fs::write(&window_file, "new window state").unwrap();
        window_storage_path(&file);
        assert_eq!(fs::read_to_string(&window_file).unwrap(), "new window state");
        assert_eq!(Settings::load(Some(&file)).notices.len(), 1);
        fs::remove_dir_all(dir).unwrap();
    }

    /// What is left in the file when `theirs` was written to it after this window
    /// had read `before`, and this window then saves `ours`.
    fn saved_after(theirs: &Settings, before: &Settings, ours: &Settings) -> Settings {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("app.ron");
        seed_profile(&file, theirs);
        ours.save_to(&file, before).unwrap();
        read_strictly(&file)
    }

    /// Two windows on one profile: the one closed last wrote its whole view,
    /// putting back every preference the other had changed.
    #[test]
    fn a_save_keeps_what_another_window_changed_and_this_one_did_not() {
        let at_launch = Settings::default();
        let other_window = Settings { theme: ThemeChoice::Light, wrap: false, ..at_launch.clone() };
        let ours = Settings { mono_pt: 20.0, wrap: true, ..at_launch.clone() };
        let merged = saved_after(&other_window, &at_launch, &ours);
        assert_eq!(merged.theme, ThemeChoice::Light, "their change survives");
        assert_eq!(merged.mono_pt, 20.0, "and so does ours");
        assert!(!merged.wrap, "a preference this window left alone is theirs");

        // Where both changed the same one, the window saving now wins.
        let ours = Settings { theme: ThemeChoice::Dark, ..at_launch.clone() };
        assert_eq!(saved_after(&other_window, &at_launch, &ours).theme, ThemeChoice::Dark);
    }

    #[test]
    fn overlapping_profile_saves_preserve_both_windows_edits() {
        use std::sync::{Barrier, mpsc};
        use std::thread;
        use std::time::Duration;

        let dir = profile("overlapping-saves");
        let file = dir.join("app.ron");
        let original = Settings::default();
        seed_profile(&file, &original);
        let a = Settings { theme: ThemeChoice::Dark, ..original.clone() };
        let b = Settings { mono_pt: 20.0, ..original.clone() };
        let lock = File::create(file.with_extension("lock")).unwrap();
        lock.lock().unwrap();
        let start = Barrier::new(3);
        let (done, finished) = mpsc::channel();
        thread::scope(|scope| {
            for settings in [&a, &b] {
                let done = done.clone();
                let (start, file, original) = (&start, &file, &original);
                scope.spawn(move || {
                    start.wait();
                    done.send(settings.save_to(file, original)).unwrap();
                });
            }
            start.wait();
            let before_unlock = finished.recv_timeout(Duration::from_millis(50));
            drop(lock);
            assert!(matches!(before_unlock, Err(mpsc::RecvTimeoutError::Timeout)));
            finished.recv().unwrap().unwrap();
            finished.recv().unwrap().unwrap();
        });

        let saved = Settings::load(Some(&file)).original;
        assert_eq!(saved.theme, ThemeChoice::Dark);
        assert_eq!(saved.mono_pt, 20.0);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_concurrent_interface_font_choice_keeps_its_regular_and_bold_faces_together() {
        let baseline = Settings { ui_font: Some(face("Original")), ..Settings::default() };
        let earlier = Settings {
            ui_font: Some(face("Earlier")), ui_font_strong: Some(face("Earlier Bold")), ..baseline.clone()
        };
        let later = Settings { ui_font: Some(face("Later")), ..baseline.clone() };
        let merged = saved_after(&earlier, &baseline, &later);
        assert_eq!(merged.ui_font, Some(face("Later")));
        assert_eq!(merged.ui_font_strong, None);
    }

    #[test]
    fn non_finite_sizes_return_to_defaults_before_clamping() {
        let settings = Settings {
            ui_pt: f32::NAN,
            mono_pt: f32::INFINITY,
            ..Settings::default()
        }
        .sanitised();

        assert_eq!(settings.ui_pt, DEFAULT_UI_PT);
        assert_eq!(settings.mono_pt, DEFAULT_MONO_PT);

        let settings = Settings {
            ui_pt: f32::NEG_INFINITY,
            mono_pt: f32::NAN,
            ..Settings::default()
        }
        .sanitised();
        assert_eq!(settings.ui_pt, DEFAULT_UI_PT);
        assert_eq!(settings.mono_pt, DEFAULT_MONO_PT);
    }

    #[test]
    fn finite_sizes_are_still_clamped_to_the_supported_range() {
        let settings = Settings {
            ui_pt: *UI_PT.start() - 1.0,
            mono_pt: *MONO_PT.end() + 1.0,
            ..Settings::default()
        }
        .sanitised();

        assert_eq!(settings.ui_pt, *UI_PT.start());
        assert_eq!(settings.mono_pt, *MONO_PT.end());
    }

    #[test]
    fn stale_syntax_themes_are_cleared_after_catalog_discovery() {
        let available = vec![("GitHub".to_string(), false), ("Dracula".to_string(), true)];
        let mut settings = Settings {
            syntax_theme: Some("Removed theme".to_string()),
            ..Settings::default()
        };

        assert!(settings.sanitise_syntax_theme(&available));
        assert_eq!(settings.syntax_theme, None);
        assert!(!settings.sanitise_syntax_theme(&available));
    }

    #[test]
    fn installed_syntax_themes_and_default_selection_are_preserved() {
        let available = vec![("GitHub".to_string(), false)];
        let mut selected = Settings {
            syntax_theme: Some("GitHub".to_string()),
            ..Settings::default()
        };
        let mut default = Settings::default();

        assert!(!selected.sanitise_syntax_theme(&available));
        assert_eq!(selected.syntax_theme.as_deref(), Some("GitHub"));
        assert!(!default.sanitise_syntax_theme(&available));
        assert_eq!(default.syntax_theme, None);
    }

    /// A release that adds a setting must not reset everybody's others.
    #[test]
    fn preferences_from_an_older_version_keep_every_choice_they_hold() {
        let dir = profile("older");
        let file = dir.join("app.ron");
        let stored = Store::from([(eframe::APP_KEY.to_owned(), "(theme:Light,wrap:false)".to_owned())]);
        write_profile(&file, &to_ron(&stored).unwrap()).unwrap();
        let loaded = Settings::load(Some(&file));
        assert!(loaded.notices.is_empty(), "{:?}", loaded.notices);
        let expected = Settings { theme: ThemeChoice::Light, wrap: false, ..Settings::default() };
        assert_eq!(loaded.settings, expected.sanitised());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_window_that_closes_last_keeps_every_choice_of_the_other() {
        let dir = profile("two-windows");
        let file = dir.join("app.ron");
        let before = Settings::default();
        seed_profile(&file, &before);
        let first = Settings { settings_open: before.settings_open, ..all_changed() };
        first.save_to(&file, &before).unwrap();
        let last = Settings { settings_open: !before.settings_open, ..before.clone() };
        last.save_to(&file, &before).unwrap();
        assert_eq!(Settings::load(Some(&file)).original, Settings { settings_open: last.settings_open, ..first });
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn salvage_ignores_nested_unknown_fields_and_closed_comments() {
        let dir = profile("salvage-nested");
        let file = dir.join("app.ron");
        // Nested struct with `theme:Dark` inside an unknown field, plus a closed
        // block comment containing `theme:Dark`, must not corrupt the real field.
        let body = "/* (theme:Dark) */\n(minimap:(theme:Dark,wrap:false),theme:Light,wrap:false,broken:@@@)";
        let stored = Store::from([(eframe::APP_KEY.to_owned(), body.to_owned())]);
        write_profile(&file, &to_ron(&stored).unwrap()).unwrap();
        let loaded = Settings::load(Some(&file));
        assert_eq!(loaded.settings.theme, ThemeChoice::Light);
        assert!(!loaded.settings.wrap);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn write_profile_preserves_symlink_target_and_lock_times_out_when_held() {
        let dir = profile("symlink-and-lock");
        let real = dir.join("real.ron");
        let link = dir.join("app.ron");
        let before = Settings::default();
        seed_profile(&real, &before);
        #[cfg(unix)]
        std::os::unix::fs::symlink(&real, &link).unwrap();
        #[cfg(unix)]
        {
            let updated = Settings { wrap: false, ..before.clone() };
            updated.save_to(&link, &before).unwrap();
            assert!(link.symlink_metadata().unwrap().file_type().is_symlink(), "app.ron symlink was replaced");
            assert!(!Settings::load(Some(&link)).settings.wrap);
        }

        // Holding an exclusive lock on the profile's lock file must fail
        // save_to promptly rather than blocking the UI thread indefinitely.
        let lock = File::create(real.with_extension("lock")).unwrap();
        acquire_lock(&lock, std::time::Duration::from_secs(1)).unwrap();
        let started = std::time::Instant::now();
        let err = Settings { wrap: true, ..before.clone() }.save_to(&real, &before).unwrap_err();
        assert!(started.elapsed() < std::time::Duration::from_secs(5), "lock wait took too long: {:?}", started.elapsed());
        assert_eq!(err.kind(), std::io::ErrorKind::WouldBlock);
        drop(lock);
        fs::remove_dir_all(dir).unwrap();
    }
}
