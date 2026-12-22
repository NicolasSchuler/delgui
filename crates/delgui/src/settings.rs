//! What survives a restart.
//!
//! Panel *contents* deliberately do not. The app exists partly so that text you
//! would not paste into a web diff can still be diffed, and writing that text to
//! `~/Library/Application Support` on a 30-second autosave timer would quietly
//! undo the whole point. Only preferences are stored.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

use delgui_core::delta::{Granularity, Whitespace};
use serde::{Deserialize, Serialize};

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

    /// Read the saved preferences and keep a byte-for-byte copy of a damaged
    /// profile before starting with defaults.
    pub fn load(file: Option<&Path>) -> Loaded {
        let mut notices = Vec::new();
        let original = file.and_then(|file| match Profile::read(file) {
            Ok(Profile::Readable { settings, .. }) => settings.map(|settings| *settings),
            Ok(Profile::Unreadable(bytes)) => {
                notices.push(match backup_profile(file, &bytes) {
                    Ok(copy) => format!(
                        "The saved preferences could not be read, so delgui started with its \
                         defaults. The unreadable file was kept as {}.",
                        copy.display()
                    ),
                    Err(error) => format!(
                        "The saved preferences could not be read, so delgui started with its \
                         defaults. Saving will leave the original in place unless a backup \
                         can be made ({error})."
                    ),
                });
                None
            }
            Err(error) => {
                notices.push(format!(
                    "The saved preferences could not be read ({error}), so delgui started \
                     with its defaults."
                ));
                None
            }
        }).unwrap_or_default();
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
        Loaded { settings, original, notices }
    }

    /// What to write when another window may have saved since this one last
    /// did: this session's value for every field it changed, the file's for the
    /// rest.
    ///
    /// Each window used to write its whole view on exit, so of two windows the
    /// one closed last put back every preference the other had changed.
    /// `last_saved` is this session's own previous write -- or what it loaded --
    /// and not the file: a field counts as changed here only if this window
    /// changed it.
    ///
    /// Destructured rather than indexed so that a new field does not compile
    /// until it has been given a side.
    pub fn merged(self, last_saved: &Self, on_disk: Self) -> Self {
        fn pick<T: PartialEq>(ours: T, before: &T, theirs: T) -> T {
            if ours == *before { theirs } else { ours }
        }
        let Self {
            theme, ui_font, ui_font_strong, mono_font, ui_pt, mono_pt, side_by_side,
            line_numbers, wrap, hunk_headers, context, whitespace, granularity,
            ignore_blank_lines, ignore_cr_at_eol, ignore_matching, syntax_theme,
            inherit_gitconfig, features, settings_open, result_placement,
        } = self;
        let (b, d) = (last_saved, on_disk);
        // The picker chooses these together. Mixing families across windows
        // can pair one window's regular face with another window's bold face.
        let (ui_font, ui_font_strong) = if ui_font == b.ui_font && ui_font_strong == b.ui_font_strong {
            (d.ui_font, d.ui_font_strong)
        } else {
            (ui_font, ui_font_strong)
        };
        Self {
            theme: pick(theme, &b.theme, d.theme),
            ui_font,
            ui_font_strong,
            mono_font: pick(mono_font, &b.mono_font, d.mono_font),
            ui_pt: pick(ui_pt, &b.ui_pt, d.ui_pt),
            mono_pt: pick(mono_pt, &b.mono_pt, d.mono_pt),
            side_by_side: pick(side_by_side, &b.side_by_side, d.side_by_side),
            line_numbers: pick(line_numbers, &b.line_numbers, d.line_numbers),
            wrap: pick(wrap, &b.wrap, d.wrap),
            hunk_headers: pick(hunk_headers, &b.hunk_headers, d.hunk_headers),
            context: pick(context, &b.context, d.context),
            whitespace: pick(whitespace, &b.whitespace, d.whitespace),
            granularity: pick(granularity, &b.granularity, d.granularity),
            ignore_blank_lines: pick(ignore_blank_lines, &b.ignore_blank_lines, d.ignore_blank_lines),
            ignore_cr_at_eol: pick(ignore_cr_at_eol, &b.ignore_cr_at_eol, d.ignore_cr_at_eol),
            ignore_matching: pick(ignore_matching, &b.ignore_matching, d.ignore_matching),
            syntax_theme: pick(syntax_theme, &b.syntax_theme, d.syntax_theme),
            inherit_gitconfig: pick(inherit_gitconfig, &b.inherit_gitconfig, d.inherit_gitconfig),
            features: pick(features, &b.features, d.features),
            settings_open: pick(settings_open, &b.settings_open, d.settings_open),
            result_placement: pick(result_placement, &b.result_placement, d.result_placement),
        }
    }

    /// Save under a profile-wide lock. The lock file stays in place: locking
    /// the preferences file itself would lock the inode the rename replaces.
    pub fn save_to(&self, file: &Path, last_saved: &Self) -> io::Result<()> {
        fs::create_dir_all(profile_dir(file))?;
        let lock = File::options().create(true).truncate(false).read(true).write(true)
            .open(file.with_extension("lock"))?;
        lock.lock()?;

        let (mut values, on_disk) = match Profile::read(file)? {
            Profile::Readable { values, settings } => (values, settings),
            Profile::Unreadable(bytes) => {
                backup_profile(file, &bytes)?;
                (HashMap::new(), None)
            }
        };
        let settings = match on_disk {
            Some(theirs) => self.clone().merged(last_saved, *theirs),
            None => self.clone(),
        };
        values.insert(eframe::APP_KEY.into(), to_ron(&settings.with_usable_sizes())?);
        write_profile(file, &to_ron(&values)?)?;
        Ok(())
    }
}

type Store = HashMap<String, String>;

enum Profile {
    Readable { values: Store, settings: Option<Box<Settings>> },
    Unreadable(Vec<u8>),
}

impl Profile {
    fn read(file: &Path) -> io::Result<Self> {
        let Some(bytes) = read_if_present(file)? else {
            return Ok(Self::Readable { values: Store::new(), settings: None });
        };
        let Ok(values) = ron::de::from_bytes::<Store>(&bytes) else {
            return Ok(Self::Unreadable(bytes));
        };
        let settings = match values.get(eframe::APP_KEY) {
            Some(text) => match ron::from_str(text) {
                Ok(settings) => Some(Box::new(settings)),
                Err(_) => return Ok(Self::Unreadable(bytes)),
            },
            None => None,
        };
        Ok(Self::Readable { values, settings })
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

fn write_profile(file: &Path, text: &str) -> io::Result<()> {
    let mut temp = tempfile::NamedTempFile::new_in(profile_dir(file))?;
    temp.write_all(text.as_bytes())?;
    temp.as_file().sync_all()?;
    temp.persist(file)?;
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
        eprintln!("delgui: could not migrate the previous window state: {error}");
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
        let stored = Store::from([(eframe::APP_KEY.to_owned(), to_ron(settings).unwrap())]);
        write_profile(file, &to_ron(&stored).unwrap()).unwrap();
    }

    #[test]
    fn unreadable_preferences_are_reported_and_kept_beside_the_new_file() {
        let dir = profile("unreadable");
        let file = dir.join("app.ron");
        let copy = dir.join("app.unreadable.ron");
        let invalid_value = to_ron(&Store::from([
            (eframe::APP_KEY.into(), "(theme:Sepia)".into()),
        ])).unwrap();
        for bytes in [b"not a settings file".as_slice(), invalid_value.as_bytes(), b"{\xff}"] {
            fs::write(&file, bytes).unwrap();
            let loaded = Settings::load(Some(&file));
            assert_eq!(fs::read(&copy).unwrap(), bytes);
            assert_eq!(loaded.notices.len(), 1, "{:?}", loaded.notices);
            assert!(loaded.notices[0].contains("could not be read"), "{:?}", loaded.notices);
            assert!(loaded.notices[0].contains(&copy.display().to_string()), "{:?}", loaded.notices);
            assert_eq!(loaded.settings, Settings::default().sanitised());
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
            (eframe::APP_KEY.into(), "(theme:Sepia)".into()),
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

    /// Two windows on one profile: the one closed last wrote its whole view,
    /// putting back every preference the other had changed.
    #[test]
    fn a_save_keeps_what_another_window_changed_and_this_one_did_not() {
        let at_launch = Settings::default();
        let other_window = Settings { theme: ThemeChoice::Light, wrap: false, ..at_launch.clone() };
        let ours = Settings { mono_pt: 20.0, wrap: true, ..at_launch.clone() };
        let merged = ours.clone().merged(&at_launch, other_window.clone());
        assert_eq!(merged.theme, ThemeChoice::Light, "their change survives");
        assert_eq!(merged.mono_pt, 20.0, "and so does ours");
        assert!(!merged.wrap, "a preference this window left alone is theirs");

        // Where both changed the same one, the window saving now wins.
        let ours = Settings { theme: ThemeChoice::Dark, ..at_launch.clone() };
        assert_eq!(ours.merged(&at_launch, other_window).theme, ThemeChoice::Dark);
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
        let face = |family: &str| Some(Face {
            family: family.into(), path: format!("{family}.ttf").into(), index: 0,
        });
        let baseline = Settings { ui_font: face("Original"), ..Settings::default() };
        let earlier = Settings {
            ui_font: face("Earlier"), ui_font_strong: face("Earlier Bold"), ..baseline.clone()
        };
        let later = Settings { ui_font: face("Later"), ..baseline.clone() };
        let merged = later.merged(&baseline, earlier);
        assert_eq!(merged.ui_font, face("Later"));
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
        let face = |family: &str| Some(Face { family: family.into(), path: format!("{family}.ttf").into(), index: 0 });
        // Every field, so that a new setting has to be added here too.
        let first = Settings {
            theme: ThemeChoice::Light, ui_font: face("One"), ui_font_strong: face("One Bold"), mono_font: face("Two"),
            ui_pt: 15.0, mono_pt: 20.0, side_by_side: !before.side_by_side, line_numbers: !before.line_numbers,
            wrap: !before.wrap, hunk_headers: !before.hunk_headers, context: Context::Whole,
            whitespace: Whitespace::All, granularity: Granularity::Line,
            ignore_blank_lines: !before.ignore_blank_lines, ignore_cr_at_eol: !before.ignore_cr_at_eol,
            ignore_matching: "^//".into(), syntax_theme: Some("Nord".into()),
            inherit_gitconfig: !before.inherit_gitconfig, features: Some(vec!["review".into()]),
            settings_open: before.settings_open, result_placement: before.result_placement,
        };
        first.save_to(&file, &before).unwrap();
        let last = Settings { settings_open: !before.settings_open, ..before.clone() };
        last.save_to(&file, &before).unwrap();
        assert_eq!(Settings::load(Some(&file)).original, Settings { settings_open: last.settings_open, ..first });
        fs::remove_dir_all(dir).unwrap();
    }
}
