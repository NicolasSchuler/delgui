//! Discovering what the user's gitconfig already tells delta.
//!
//! delta reads `[delta]` from `$HOME/.gitconfig` and, when run inside a repo,
//! from that repo's `.git/config`; it also honours `DELTA_FEATURES`. It does
//! *not* honour `GIT_CONFIG_GLOBAL` or the other variables that point Git at
//! different files. We ask `git` rather than parsing the files ourselves so
//! include directives, conditional includes and precedence all behave the way
//! delta will see them, and take those variables away from it.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::delta::{DeltaError, Options, clear_config_overrides, git, map_run_error};
use crate::process::{PROCESS_LIMITS, ProcessLimits, run_simple_command};

/// delta options as git reported them, from option name to raw value.
///
/// Names carry neither the `delta.` prefix nor a feature name (`side-by-side`,
/// `syntax-theme`). Values stay the strings git printed, because only a few are
/// ever interpreted here and those have to follow git's boolean spellings; a
/// valueless entry, which git treats as true, is stored as `"true"`.
pub type Settings = BTreeMap<String, String>;

/// View modes inherited when the corresponding command-line flag is omitted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InheritedViewModes {
    /// Whether delta would draw side by side: `side-by-side` resolves true and
    /// `color-only` does not, since delta's `color-only` turns side-by-side off.
    pub side_by_side: bool,
    /// Whether delta would draw line numbers. Turning `side-by-side` on
    /// anywhere turns this on as well, because delta's side-by-side mode
    /// always draws them.
    pub line_numbers: bool,
    /// Whether long lines wrap: true unless `wrap-max-lines` resolves to `0`,
    /// which is how delta switches wrapping off. An unset value, or one that
    /// is not a number such as `unlimited`, counts as wrapping; delta's own
    /// default is two wrapped lines.
    pub wrap: bool,
}

const BUILTIN_FEATURES: &[&str] = &[
    "color-only",
    "diff-highlight",
    "diff-so-fancy",
    "hyperlinks",
    "line-numbers",
    "navigate",
    "raw",
    "side-by-side",
];

/// Whether delta has a feature of this name without any `[delta "name"]` section,
/// such as `line-numbers`.
pub fn is_builtin_feature(name: &str) -> bool {
    BUILTIN_FEATURES.contains(&name)
}

/// The `[delta]` configuration git reports, split the way delta reads it.
///
/// Built by [`discover`]. delta still reads the gitconfig itself whenever it
/// is inherited; this copy exists so the app can show where the settings came
/// from, offer the feature presets, and work out whether a toolbar choice
/// contradicts them.
#[derive(Debug, Default, Clone)]
pub struct DeltaConfig {
    /// Plain `[delta]` entries, keyed without the `delta.` prefix.
    pub settings: Settings,
    /// Named presets from `[delta "name"]` sections. A name can contain dots.
    pub features: BTreeMap<String, Settings>,
    /// Features delta will activate on its own, from `delta.features` and then
    /// `DELTA_FEATURES`.
    pub active: Vec<String>,
    /// Config files that contributed, for showing the user where this came from.
    pub sources: Vec<PathBuf>,
    /// The syntax theme `BAT_THEME` names. delta uses it when neither `[delta]`
    /// nor a feature sets `syntax-theme`, without any gitconfig as well.
    pub bat_theme: Option<String>,
}

impl DeltaConfig {
    /// Whether there is nothing for delta to inherit.
    ///
    /// True when git reported no `[delta]` settings and no feature sections,
    /// and neither `delta.features` nor `DELTA_FEATURES` activates anything;
    /// the settings panel then says delta's own defaults are in force. A theme
    /// from `BAT_THEME` does not count, since it is not part of any gitconfig.
    pub fn is_empty(&self) -> bool {
        self.settings.is_empty() && self.features.is_empty() && self.active.is_empty()
    }

    /// Feature names offered in the UI: those defined as sections, plus any
    /// named in `delta.features` that has no section of its own. That can be one
    /// of delta's own (see [`is_builtin_feature`]) or a name that delta ignores.
    pub fn selectable_features(&self) -> Vec<String> {
        let mut names: Vec<String> = self.features.keys().cloned().collect();
        for a in &self.active {
            if !names.contains(a) {
                names.push(a.clone());
            }
        }
        names.sort();
        names
    }

    /// Resolve the view settings relevant to deciding whether a toolbar change
    /// needs `--no-gitconfig`. The selected list replaces `delta.features`:
    /// `[delta]` settings win, then later selected features and their children.
    pub fn inherited_view_modes<'a>(
        &'a self,
        selected: impl IntoIterator<Item = &'a str>,
    ) -> InheritedViewModes {
        let features = self.features_in_effect(selected);
        let enabled = |key| {
            self.view_setting(key, &features)
                .and_then(parse_bool)
                .unwrap_or(false)
        };
        InheritedViewModes {
            side_by_side: enabled("side-by-side") && !enabled("color-only"),
            line_numbers: enabled("line-numbers"),
            wrap: self
                .view_setting("wrap-max-lines", &features)
                .and_then(|value| value.parse::<usize>().ok())
                != Some(0),
        }
    }

    /// Every option delta takes from this configuration for a render with
    /// `options`, each with the value that wins. Empty when `options` does not
    /// inherit gitconfig.
    ///
    /// `[delta]` settings win, then later selected features and their children.
    /// `[delta "line-numbers"]` and `[delta "side-by-side"]` count once that
    /// view is on, because delta applies a feature named after a flag together
    /// with the flag. What the features built into delta set is not included.
    pub fn inherited_by(&self, options: &Options) -> Settings {
        if !options.inherit_gitconfig {
            return Settings::new();
        }
        let flags = [("line-numbers", options.line_numbers), ("side-by-side", options.side_by_side)];
        let flags = flags.iter().filter(|(_, on)| *on).map(|(name, _)| *name);
        let mut settings = self.settings.clone();
        for name in self.features_in_effect(flags.chain(options.features.iter().map(String::as_str))) {
            for (key, value) in self.features.get(name).into_iter().flatten() {
                settings.entry(key.clone()).or_insert_with(|| value.clone());
            }
        }
        settings
    }

    /// The selected features and all they bring with them, the winner first.
    fn features_in_effect<'a>(&'a self, selected: impl IntoIterator<Item = &'a str>) -> Vec<&'a str> {
        let selected: Vec<_> = selected.into_iter().collect();
        let mut features = Vec::new();
        for name in selected.into_iter().rev() {
            self.collect_feature(name, &mut features);
        }
        self.collect_feature_flags(&self.settings, &mut features);
        features
    }

    fn view_setting<'a>(&'a self, key: &str, features: &[&str]) -> Option<&'a str> {
        self.settings.get(key).map(String::as_str).or_else(|| {
            features.iter().find_map(|name| {
                self.features
                    .get(*name)
                    .and_then(|settings| settings.get(key))
                    .map(String::as_str)
                    .or_else(|| {
                        matches!(
                            (key, *name),
                            ("side-by-side", "side-by-side") | ("line-numbers", "line-numbers")
                        )
                        .then_some("true")
                    })
            })
        })
    }

    fn collect_feature<'a>(&'a self, name: &'a str, features: &mut Vec<&'a str>) {
        if features.contains(&name) {
            return;
        }
        Self::collect_builtin(name, features);
        if let Some(settings) = self.features.get(name) {
            if let Some(children) = settings.get("features") {
                for child in children.split_whitespace().rev() {
                    self.collect_feature(child, features);
                }
            }
            self.collect_feature_flags(settings, features);
        }
    }

    fn collect_feature_flags(&self, settings: &Settings, features: &mut Vec<&str>) {
        for &name in BUILTIN_FEATURES {
            if settings.get(name).and_then(|value| parse_bool(value)) == Some(true) {
                Self::collect_builtin(name, features);
            }
        }
    }

    fn collect_builtin<'a>(name: &'a str, features: &mut Vec<&'a str>) {
        if !features.contains(&name) {
            features.push(name);
            if name == "side-by-side" {
                Self::collect_builtin("line-numbers", features);
            }
        }
    }
}

pub(crate) fn parse_bool(value: &str) -> Option<bool> {
    match value.to_ascii_lowercase().as_str() {
        "true" | "yes" | "on" => Some(true),
        "false" | "no" | "off" | "" => Some(false),
        value => value.parse::<i64>().ok().map(|number| number != 0),
    }
}

/// Ask Git what delta would see, and apply `DELTA_FEATURES` once.
///
/// The working directory determines whether a repository's local settings
/// are visible. A successful lookup can return an empty configuration.
///
/// # Errors
///
/// Returns [`DeltaError`] if Git cannot read its configuration, fails to
/// start or exceeds [`PROCESS_LIMITS`].
pub fn discover(cwd: Option<&Path>) -> Result<DeltaConfig, DeltaError> {
    let mut cmd = Command::new(git());
    cmd.args(["config", "--show-origin", "--get-regexp", r"^delta\."]);
    clear_config_overrides(&mut cmd);
    // Git follows these to other files and delta does not (research.md §4). A
    // preset found that way could be ticked and would do nothing.
    for name in ["GIT_CONFIG_GLOBAL", "GIT_CONFIG_NOSYSTEM", "GIT_CONFIG", "GIT_DIR"] {
        cmd.env_remove(name);
    }
    // The one system-wide file delta reads. Homebrew's Git has another.
    cmd.env("GIT_CONFIG_SYSTEM", "/etc/gitconfig");
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }
    let mut cfg = read_config(cmd, PROCESS_LIMITS)?;
    cfg.bat_theme = std::env::var("BAT_THEME").ok();

    // DELTA_FEATURES is read after delta.features and can add to it. A leading
    // '+' means "append to what gitconfig said"; without it, it replaces.
    if let Ok(env) = std::env::var("DELTA_FEATURES") {
        let env = env.trim();
        match env.strip_prefix('+') {
            Some(rest) => cfg.active.extend(rest.split_whitespace().map(String::from)),
            None if !env.is_empty() => {
                cfg.active = env.split_whitespace().map(String::from).collect();
            }
            None => {}
        }
    }
    Ok(cfg)
}

fn read_config(cmd: Command, limits: ProcessLimits) -> Result<DeltaConfig, DeltaError> {
    let out = run_simple_command(cmd, "git config", limits)
        .map_err(|e| map_run_error(e, DeltaError::GitNotFound))?;
    // --get-regexp exits 1 with no output when the user has no [delta] entries.
    if out.status.code() == Some(1) && out.stdout.is_empty() && out.stderr.is_empty() {
        return Ok(DeltaConfig::default());
    }
    if !out.status.success() {
        // A malformed config can contain credentials. Do not echo its contents.
        return Err(DeltaError::GitRefused {
            code: out.status.code(),
            message: "Could not read the Git configuration. Check it with `git config --list`.".into(),
        });
    }
    Ok(parse_git_output(&String::from_utf8_lossy(&out.stdout)))
}

fn parse_git_output(text: &str) -> DeltaConfig {
    let mut cfg = DeltaConfig::default();
    for line in text.lines() {
        // `file:/path/to/config\tdelta.key value`
        let (origin, entry) = match line.split_once('\t') {
            Some((o, e)) => (Some(o), e),
            None => (None, line),
        };
        if let Some(path) = origin.and_then(|o| o.strip_prefix("file:")) {
            let path = PathBuf::from(path);
            if !cfg.sources.contains(&path) {
                cfg.sources.push(path);
            }
        }
        let (key, value) = match entry.split_once(' ') {
            // Kept to the last blank: Git has dropped what the file did not
            // quote, and a number format is as wide as its quoted ones make it.
            Some((k, v)) => (k, v),
            // Git distinguishes a valueless boolean (true) from an explicitly
            // empty value (false), which has a trailing space in this output.
            None => (entry, "true"),
        };
        let Some(rest) = key.strip_prefix("delta.") else {
            continue;
        };

        // `delta.side-by-side` is a setting; `delta.mypreset.line-numbers` is an
        // entry inside the named feature `mypreset`. The last dot separates them:
        // a name such as `my.preset` can hold dots, an option cannot.
        match rest.rsplit_once('.') {
            Some((feature, option)) => {
                cfg.features
                    .entry(feature.to_string())
                    .or_default()
                    .insert(option.to_string(), value.to_string());
            }
            None if rest == "features" => {
                cfg.active = value.split_whitespace().map(String::from).collect();
            }
            None => {
                cfg.settings.insert(rest.to_string(), value.to_string());
            }
        }
    }
    cfg
}

#[cfg(test)]
mod tests {
    use super::{DeltaError, InheritedViewModes, Options, PROCESS_LIMITS, ProcessLimits, parse_git_output, read_config};
    use std::process::Command;
    use std::time::Duration;

    #[test]
    fn config_discovery_distinguishes_no_matches_from_failure_and_limits() {
        let run = |script: &str, limits| {
            let mut command = Command::new("sh");
            command.args(["-c", script]);
            read_config(command, limits)
        };
        assert!(run("exit 1", PROCESS_LIMITS).unwrap().is_empty());
        for script in ["echo private >&2; exit 1", "echo 'delta.key private'; exit 3"] {
            let error = run(script, PROCESS_LIMITS).unwrap_err();
            assert!(matches!(error, DeltaError::GitRefused { .. }));
            assert!(!error.to_string().contains("private"));
        }
        let short = ProcessLimits { timeout: Duration::from_millis(50), ..PROCESS_LIMITS };
        assert!(matches!(
            run("sleep 30", short),
            Err(DeltaError::TimedOut { program: "git config", .. })
        ));
        let small = ProcessLimits { stdout_bytes: 8, ..PROCESS_LIMITS };
        assert!(matches!(
            run("echo 'delta.features review'", small),
            Err(DeltaError::OutputTooLarge { program: "git config", .. })
        ));
    }

    fn inherited(text: &str, selected: &[&str]) -> InheritedViewModes {
        parse_git_output(text).inherited_view_modes(selected.iter().copied())
    }

    #[test]
    fn themes_and_unselected_features_do_not_force_view_modes() {
        assert_eq!(
            inherited(
                "delta.syntax-theme GitHub\ndelta.features wide\ndelta.wide.side-by-side true\n",
                &[],
            ),
            InheritedViewModes {
                side_by_side: false,
                line_numbers: false,
                wrap: true,
            }
        );
    }

    #[test]
    fn selected_builtin_and_nested_features_enable_view_modes() {
        assert_eq!(
            inherited(
                "delta.review.features wide\ndelta.wide.side-by-side true\ndelta.wide.wrap-max-lines 0\n",
                &["review"],
            ),
            InheritedViewModes {
                side_by_side: true,
                line_numbers: true,
                wrap: false,
            }
        );
        assert!(inherited("", &["line-numbers"]).line_numbers);
        let builtin = inherited("", &["side-by-side"]);
        assert!(builtin.side_by_side && builtin.line_numbers);
    }

    #[test]
    fn main_settings_override_features_and_later_features_override_earlier_ones() {
        let config = "delta.a.side-by-side true\ndelta.b.side-by-side false\n";
        assert!(!inherited(config, &["a", "b"]).side_by_side);
        assert!(inherited(config, &["b", "a"]).side_by_side);
        let main_override = inherited(
            "delta.side-by-side false\ndelta.line-numbers false\ndelta.wrap-max-lines 3\n\
             delta.wide.side-by-side true\ndelta.wide.wrap-max-lines 0\n",
            &["wide"],
        );
        assert_eq!(
            main_override,
            InheritedViewModes {
                side_by_side: false,
                line_numbers: false,
                wrap: true,
            }
        );
    }

    #[test]
    fn parent_features_override_children_and_cycles_stop() {
        assert!(
            !inherited(
                "delta.parent.features child\ndelta.parent.side-by-side false\n\
             delta.child.features parent\ndelta.child.side-by-side true\n",
                &["parent"],
            )
            .side_by_side
        );
        // The builtin still activates line numbers even when its own
        // side-by-side default is overridden by the main section.
        let modes = inherited("delta.side-by-side false\n", &["side-by-side"]);
        assert!(!modes.side_by_side && modes.line_numbers);
    }

    /// Whatever stands here wins over what delgui would state on its own, so a
    /// preset that is not in effect must not count and one that is has to.
    #[test]
    fn an_option_is_inherited_from_whatever_delta_applies() {
        let config = parse_git_output(
            "delta.tabs 3\ndelta.a.tabs 5\ndelta.a.max-line-length 100\ndelta.b.max-line-length 200\n\
             delta.b.features child\ndelta.child.max-line-length 300\ndelta.child.syntax-theme GitHub\n\
             delta.line-numbers.line-numbers-minus-style blue\ndelta.line-numbers.max-line-length 400\n",
        );
        let get = |features: &[&str], line_numbers, key: &str| {
            let features = features.iter().map(|name| name.to_string()).collect();
            config.inherited_by(&Options { features, line_numbers, ..Options::default() }).get(key).cloned()
        };
        assert_eq!(get(&["a"], false, "tabs").as_deref(), Some("3"), "[delta] wins");
        assert_eq!(get(&["a", "b"], true, "max-line-length").as_deref(), Some("200"), "then the last preset");
        assert_eq!(get(&["b", "a"], true, "max-line-length").as_deref(), Some("100"));
        assert_eq!(get(&["b"], false, "syntax-theme").as_deref(), Some("GitHub"), "with what it brings along");
        assert_eq!(get(&["a"], false, "syntax-theme"), None);
        assert_eq!(get(&[], true, "max-line-length").as_deref(), Some("400"), "a section named after a flag");
        assert_eq!(get(&[], false, "line-numbers-minus-style"), None, "only along with that flag");
        let off = Options { inherit_gitconfig: false, ..Options::default() };
        assert!(config.inherited_by(&off).is_empty());
    }

    #[test]
    fn git_boolean_spellings_and_empty_values_are_distinguished() {
        for value in ["true", "YES", "on", "1", "-2"] {
            assert!(inherited(&format!("delta.side-by-side {value}\n"), &[]).side_by_side);
        }
        for value in ["false", "NO", "off", "0", ""] {
            assert!(!inherited(&format!("delta.side-by-side {value}\n"), &[]).side_by_side);
        }
        assert!(inherited("delta.side-by-side\n", &[]).side_by_side);
    }

    #[test]
    fn separates_settings_from_named_features() {
        let cfg = parse_git_output(
            "file:/Users/x/.gitconfig\tdelta.features mypreset decorations\n\
             file:/Users/x/.gitconfig\tdelta.side-by-side true\n\
             file:/Users/x/.gitconfig\tdelta.mypreset.line-numbers true\n\
             file:/Users/x/.gitconfig\tdelta.mypreset.syntax-theme GitHub\n\
             file:/repo/.git/config\tdelta.decorations.hunk-header-style file line-number\n",
        );
        assert_eq!(
            cfg.settings.get("side-by-side").map(String::as_str),
            Some("true")
        );
        assert_eq!(cfg.active, vec!["mypreset", "decorations"]);
        assert_eq!(cfg.features["mypreset"]["syntax-theme"], "GitHub");
        assert_eq!(
            cfg.features["decorations"]["hunk-header-style"],
            "file line-number"
        );
        assert_eq!(cfg.sources.len(), 2);
    }

    #[test]
    fn an_absent_delta_section_is_empty_not_an_error() {
        assert!(parse_git_output("").is_empty());
    }

    /// The common case on a machine where delta is installed but never tuned.
    #[test]
    fn selectable_features_include_builtins_named_without_a_section() {
        let cfg = parse_git_output("file:/x\tdelta.features line-numbers decorations\n");
        assert_eq!(
            cfg.selectable_features(),
            vec!["decorations", "line-numbers"]
        );
    }
}
