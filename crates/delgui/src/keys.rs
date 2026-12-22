//! The keyboard map, in one place so the handler and the help overlay agree.

use std::sync::LazyLock;

use egui::{Key, Modifiers};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Action {
    OpenFile,
    CloseWindow,
    Quit,
    Compare,
    Find,
    NextMatch,
    PreviousMatch,
    NextChange,
    PreviousChange,
    GoToDiff,
    AddPanel,
    RemovePanel,
    PasteIntoNewPanel,
    ShowDiff(usize),
    MakeReference,
    SwapSides,
    ToggleSideBySide,
    ToggleLineNumbers,
    ToggleWrap,
    ToggleSettings,
    ToggleHelp,
    SaveResult,
    SaveResultAs,
    TakeCurrentDifference,
    UndoTake,
    RedoTake,
}

pub struct Binding {
    /// Both spellings, not the picked one: `docs::reference` prints a table
    /// that has to come out the same on every platform.
    pub mac: String,
    pub other: String,
    pub describe: &'static str,
    pub group: &'static str,
    pub action: Action,
    key: Key,
    mods: Modifiers,
}

impl Binding {
    /// The chord as this platform writes it.
    pub fn label(&self) -> &str {
        if cfg!(target_os = "macos") { &self.mac } else { &self.other }
    }

    /// The keys themselves, for a test that presses them.
    #[cfg(test)]
    pub fn chord(&self) -> (Modifiers, Key) {
        (self.mods, self.key)
    }

    fn matches_modifiers(&self, modifiers: Modifiers) -> bool {
        // On macOS, egui's `cmd_ctrl_matches` ignores a held Control alongside
        // Command. Reject Ctrl+Cmd chords for bindings that do not ask for Ctrl.
        if modifiers.mac_cmd && modifiers.ctrl && !self.mods.ctrl {
            return false;
        }
        // Slash and backslash need Shift or Alt on some keyboard layouts. The
        // logical key already identifies the symbol, and neither has a second
        // binding that uses those modifiers. Keep every other chord exact so
        // Save As, for example, cannot also dispatch Save.
        if matches!(self.key, Key::Slash | Key::Backslash) {
            modifiers.matches_logically(self.mods)
        } else {
            modifiers.matches_exact(self.mods)
        }
    }
}

const CMD: Modifiers = Modifiers::COMMAND;
const CMD_SHIFT: Modifiers = Modifiers {
    shift: true,
    ..Modifiers::COMMAND
};
const CMD_ALT: Modifiers = Modifiers {
    alt: true,
    ..Modifiers::COMMAND
};

/// The keys that show a panel's diff, the first panel's first.
const PANEL_KEYS: [Key; 6] = [Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5, Key::Num6];

/// A chord the way macOS writes it, and the way everything else does.
///
/// Made from the keys that trigger it, so a chord that moves takes its name
/// along to the overlay, the tooltips and the reference.
///
/// Enter is a word on macOS too: `⏎` is absent from the fonts egui bundles, so
/// relying on platform fallback can draw the primary shortcut as an empty box.
fn chord(mods: Modifiers, key: Key) -> (String, String) {
    let (mac, other) = match key {
        Key::ArrowUp => ("↑".to_owned(), "Up".to_owned()),
        Key::ArrowDown => ("↓".to_owned(), "Down".to_owned()),
        // One row in the overlay stands for all of these.
        key if PANEL_KEYS.contains(&key) => {
            let range = format!("1…{}", PANEL_KEYS.len());
            (range.clone(), range)
        }
        key => (key.symbol_or_name().to_owned(), key.symbol_or_name().to_owned()),
    };
    let held = |held: bool, name: &'static str| if held { name } else { "" };
    (
        format!("⌘{}{}{mac}", held(mods.shift, "⇧"), held(mods.alt, "⌥")),
        format!("Ctrl+{}{}{other}", held(mods.shift, "Shift+"), held(mods.alt, "Alt+")),
    )
}

/// How the first binding for `action` is written here. A second one only helps
/// out on some keyboard layouts.
fn label_of(action: Action) -> &'static str {
    let binding = bindings().iter().find(|binding| binding.action == action);
    binding.expect("every shortcut the window names has a binding").label()
}

pub fn compare_label() -> &'static str {
    label_of(Action::Compare)
}

pub fn help_label() -> &'static str {
    label_of(Action::ToggleHelp)
}

pub fn paste_panel_label() -> &'static str {
    label_of(Action::PasteIntoNewPanel)
}

pub fn help_hint() -> String {
    format!("Keyboard shortcuts  {}", help_label())
}

/// ⌘S was the side-by-side toggle until the app could write a file. Once it can,
/// a user finishing a merge presses ⌘S and must not get a layout flip.
pub fn save_label() -> &'static str {
    label_of(Action::SaveResult)
}

pub fn take_label() -> &'static str {
    label_of(Action::TakeCurrentDifference)
}

pub fn close_label() -> &'static str {
    label_of(Action::CloseWindow)
}

pub fn swap_label() -> &'static str {
    label_of(Action::SwapSides)
}

pub fn settings_hint() -> String {
    format!("Settings  {}", label_of(Action::ToggleSettings))
}

/// The toolbar's view toggles say what they do and the chord that flips them,
/// in the help button's "what  chord" shape.
pub fn side_by_side_hint() -> String {
    format!("Old and new in two columns, not one  {}", label_of(Action::ToggleSideBySide))
}

pub fn line_numbers_hint() -> String {
    format!("Line numbers beside each line  {}", label_of(Action::ToggleLineNumbers))
}

pub fn wrap_hint() -> String {
    format!("Wrap long lines instead of cutting them off  {}", label_of(Action::ToggleWrap))
}

/// Every shortcut, in the order the overlay and the reference list them.
pub fn bindings() -> &'static [Binding] {
    static BINDINGS: LazyLock<Vec<Binding>> = LazyLock::new(all_bindings);
    &BINDINGS
}

fn all_bindings() -> Vec<Binding> {
    let bind = |group, action, mods, key, describe| {
        let (mac, other) = chord(mods, key);
        Binding { mac, other, describe, group, action, key, mods }
    };
    let mut v = vec![
        bind("file", Action::OpenFile, CMD, Key::O, "open a file"),
        bind("file", Action::CloseWindow, CMD, Key::W, "close the window"),
        // On macOS AppKit claims the chord for its Quit item. `crate::menu`
        // delivers the resulting application request to the same guard as ⌘W.
        bind("file", Action::Quit, CMD, Key::Q, "quit"),
        // The toolbar button's name, so the overlay and the reference
        // call this what the window does.
        bind("compare", Action::Compare, CMD, Key::Enter, "compare now"),
        bind("compare", Action::Find, CMD, Key::F, "find in the diff"),
        // ⌘G/⌘⇧G are what every macOS app binds find-next to, and F7/⇧F7 -- what
        // the IDEs use for the next difference -- cannot be borrowed: a bare
        // keypress would fire while typing into a panel.
        bind("compare", Action::NextMatch, CMD, Key::G, "next match"),
        bind("compare", Action::PreviousMatch, CMD_SHIFT, Key::G, "previous match"),
        bind("compare", Action::NextChange, CMD_ALT, Key::ArrowDown, "jump to the next difference"),
        bind("compare", Action::PreviousChange, CMD_ALT, Key::ArrowUp, "jump to the previous difference"),
        // ⌃D deletes forwards in a macOS text field and ⌘⌥D hides the Dock, but ⌘D is free. So is
        // Ctrl+D on Linux, where a desktop shows itself with Super+D or Ctrl+Alt+D.
        bind("compare", Action::GoToDiff, CMD, Key::D, "go to the diff"),
        bind("compare", Action::MakeReference, CMD, Key::R, "make the candidate on screen the baseline"),
        bind("compare", Action::SwapSides, CMD_SHIFT, Key::R, "swap the two sides"),
        bind("panels", Action::AddPanel, CMD, Key::N, "add a panel"),
        bind("panels", Action::RemovePanel, CMD_SHIFT, Key::W, "remove or clear the candidate on screen"),
        bind("panels", Action::PasteIntoNewPanel, CMD_SHIFT, Key::V, "paste into a fresh panel"),
        bind("view", Action::ToggleSideBySide, CMD_ALT, Key::S, "side by side"),
        bind("view", Action::ToggleLineNumbers, CMD, Key::L, "line numbers"),
        // On macOS, winit discards Option's character transformation
        // under Command, so QWERTZ's Option+Shift+7 becomes Slash instead
        // of Backslash. Give Wrap a primary chord independent of that path.
        bind("view", Action::ToggleWrap, CMD_SHIFT, Key::L, "wrap long lines"),
        bind("view", Action::ToggleWrap, CMD, Key::Backslash, "wrap long lines (alternate)"),
        bind("view", Action::ToggleSettings, CMD, Key::Comma, "settings"),
        // Read beside the chord in the overlay and as a heading in the
        // reference, so it names the thing rather than pointing at it.
        bind("view", Action::ToggleHelp, CMD, Key::Slash, "keyboard shortcuts"),
        bind("result", Action::SaveResult, CMD, Key::S, "save the result to a file"),
        bind("result", Action::SaveResultAs, CMD_SHIFT, Key::S, "save the result as a new file"),
        bind("result", Action::TakeCurrentDifference, CMD_SHIFT, Key::Enter, "take the current difference into the result"),
        bind("result", Action::UndoTake, CMD, Key::Z, "undo the last take"),
        bind("result", Action::RedoTake, CMD_SHIFT, Key::Z, "redo the last take"),
    ];
    // Number keys select which panel's diff is on screen.
    for (i, key) in PANEL_KEYS.into_iter().enumerate() {
        v.push(bind("panels", Action::ShowDiff(i), CMD, key, "show that panel's diff"));
    }
    v
}

/// Shortcuts in the order they were pressed this frame.
pub fn pressed(input: &egui::InputState) -> Vec<Action> {
    let bindings = bindings();
    let mut actions = Vec::new();
    // A take followed immediately by Save has to write the edited result.
    // Use each event's modifiers, which may have changed by the end of the frame.
    for event in &input.events {
        let egui::Event::Key { key, pressed: true, repeat, modifiers, .. } = event else {
            continue;
        };
        let Some(binding) = bindings.iter().find(|b| b.key == *key && b.matches_modifiers(*modifiers)) else {
            continue;
        };
        let action = binding.action;
        // Only navigation and undo/redo should repeat while a chord is held;
        // holding Add/Remove/Take/Save/Close must never fire repeatedly.
        let repeats_allowed = matches!(
            action,
            Action::NextMatch
                | Action::PreviousMatch
                | Action::NextChange
                | Action::PreviousChange
                | Action::UndoTake
                | Action::RedoTake
        );
        if *repeat && !repeats_allowed {
            continue;
        }
        if !actions.contains(&action) {
            actions.push(action);
        }
    }
    actions
}

/// The pastes that ⌘⇧V puts into panels of their own.
///
/// egui-winit turns ⌘V and ⌘⇧V into `Paste(text)`, with no key press. If the clipboard
/// holds no text there is no event at all, and only the key that goes up again tells
/// that it was pressed.
#[derive(Default)]
pub struct PanelPastes {
    /// `None` for a press that brought nothing.
    waiting: Vec<Option<String>>,
    /// V went down as a key, or brought a text.
    v_is_down: bool,
    /// ⌘ and ⇧ were held since V last went up.
    chord_was_held: bool,
}

fn matches_cmd_shift(modifiers: Modifiers) -> bool {
    !(modifiers.mac_cmd && modifiers.ctrl) && modifiers.matches_exact(CMD_SHIFT)
}

impl PanelPastes {
    /// Record that an `Event::Paste` arrived and was stripped before [`Self::claim`]
    /// (for example because it exceeded the panel byte limit), so releasing `V`
    /// does not report an empty clipboard.
    pub fn note_paste_intercepted(&mut self) {
        self.v_is_down = true;
    }

    /// Claim the pastes before a focused text field can insert them. `modifiers`
    /// are the ones held before this input. When `deliver` is `false` (for
    /// example while a modal dialog is open), key and modifier state is still
    /// tracked so nothing goes stale, but pastes are not queued.
    pub fn claim(&mut self, input: &mut egui::RawInput, mut modifiers: Modifiers, deliver: bool) {
        if matches_cmd_shift(modifiers) {
            self.chord_was_held = true;
        }
        input.events.retain_mut(|event| {
            match event {
                // The modifiers at a paste can differ from those at either frame boundary.
                egui::Event::ModifiersChanged(next) => {
                    modifiers = *next;
                    if matches_cmd_shift(modifiers) {
                        self.chord_was_held = true;
                    } else if modifiers.command {
                        // A fresh non-Shift Command chord (e.g. plain ⌘V after
                        // an earlier ⌘⇧Z) supersedes any earlier ⌘⇧ state.
                        self.chord_was_held = false;
                    }
                }
                egui::Event::WindowFocused(false) => {
                    modifiers = Modifiers::NONE;
                    (self.v_is_down, self.chord_was_held) = (false, false);
                }
                egui::Event::Paste(text) => {
                    self.v_is_down = true;
                    if deliver && matches_cmd_shift(modifiers) {
                        self.waiting.push(Some(std::mem::take(text)));
                        return false;
                    }
                }
                egui::Event::Key { key: Key::V, pressed: true, .. } => self.v_is_down = true,
                egui::Event::Key { key: Key::V, pressed: false, .. } => {
                    if deliver && self.chord_was_held && !self.v_is_down {
                        self.waiting.push(None);
                    }
                    (self.v_is_down, self.chord_was_held) = (false, matches_cmd_shift(modifiers));
                }
                egui::Event::Key { pressed: true, .. } => {
                    // Another key used this ⌘⇧ chord (e.g. ⌘⇧Z), so a later
                    // bare `V` release must not look like an empty ⌘⇧V.
                    self.chord_was_held = false;
                }
                _ => {}
            }
            true
        });
    }

    /// What was claimed since the last call: the texts, and `None` for a press without one.
    pub fn take(&mut self) -> Vec<Option<String>> {
        std::mem::take(&mut self.waiting)
    }
}

/// Keep an app shortcut from also reaching the focused widget. In particular,
/// egui activates a focused button on Enter even when modifiers are held.
pub fn consume(input: &mut egui::InputState, action: Action) {
    for binding in bindings().iter().filter(|binding| binding.action == action) {
        input.events.retain(|event| !matches!(
            event,
            egui::Event::Key { key, pressed: true, modifiers, .. }
                if *key == binding.key && binding.matches_modifiers(*modifiers)
        ));
    }
}

pub struct HelpRow {
    pub label: &'static str,
    pub describe: &'static str,
    pub group: &'static str,
}

/// The help overlay's contents: every chord once, with the numeric block
/// collapsed, plus the things you do with the mouse -- which are half of how
/// the app is operated and were documented nowhere.
pub fn help_rows() -> Vec<HelpRow> {
    let mut rows: Vec<HelpRow> = Vec::new();
    for group in ["file", "compare", "panels", "result", "view"] {
        for b in bindings().iter().filter(|b| b.group == group) {
            if !rows.iter().any(|r| r.label == b.label()) {
                rows.push(HelpRow {
                    label: b.label(),
                    describe: b.describe,
                    group: b.group,
                });
            }
        }
    }
    rows.push(HelpRow {
        label: "drop",
        describe: "open files in the panels",
        group: "mouse",
    });
    rows.push(HelpRow {
        label: "click A, B, …",
        describe: "make that panel the baseline the others are compared against",
        group: "mouse",
    });
    rows.push(HelpRow {
        label: "⋯",
        describe: "open, reload, follow on disk, clear, remove",
        group: "mouse",
    });
    rows.push(HelpRow {
        label: "Combine…",
        describe: "build a result you can take differences into",
        group: "result",
    });
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What is claimed from these frames, each with its events.
    fn claimed(frames: &[Vec<egui::Event>]) -> Vec<Option<String>> {
        let (mut pastes, mut held) = (PanelPastes::default(), Modifiers::NONE);
        for events in frames {
            let mut input = egui::RawInput { events: events.clone(), ..Default::default() };
            pastes.claim(&mut input, held, true);
            for event in events {
                match event {
                    egui::Event::ModifiersChanged(next) => held = *next,
                    egui::Event::WindowFocused(false) => held = Modifiers::NONE,
                    _ => {}
                }
            }
        }
        pastes.take()
    }

    #[test]
    fn a_panel_paste_without_a_text_is_noticed_when_the_key_goes_up() {
        use egui::Event::{ModifiersChanged, Paste, WindowFocused};
        let v = |pressed| egui::Event::Key { key: Key::V, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
        let (held, only_command, none) = (ModifiersChanged(CMD_SHIFT), ModifiersChanged(Modifiers::COMMAND), ModifiersChanged(Modifiers::NONE));
        let text = || Paste("text".into());
        let one = |frame: Vec<egui::Event>| frame.into_iter().map(|event| vec![event]).collect::<Vec<_>>();
        for (case, events, expected) in [
            ("a text", vec![held.clone(), text(), v(false), none.clone()], vec![Some("text".into())]),
            ("no text", vec![held.clone(), v(false), none.clone()], vec![None]),
            ("the modifiers let go first", vec![held.clone(), none.clone(), v(false)], vec![None]),
            ("twice without letting go of the modifiers", vec![held.clone(), v(false), v(false)], vec![None, None]),
            ("⌘V without a text", vec![only_command.clone(), v(false), none.clone()], vec![]),
            ("a v typed after the modifiers", vec![held.clone(), none.clone(), v(true), v(false)], vec![]),
            ("a text, and the key let go of last", vec![held.clone(), text(), none.clone(), v(false)], vec![Some("text".into())]),
            ("pressed in another window", vec![held.clone(), WindowFocused(false), WindowFocused(true), v(false)], vec![]),
        ] {
            assert_eq!(claimed(&one(events.clone())), expected, "{case}, one event in each frame");
            assert_eq!(claimed(&[events]), expected, "{case}, in one frame");
        }
    }

    fn dispatch(key: Key, modifiers: Modifiers) -> Vec<Action> {
        dispatch_on(&egui::Context::default(), key, modifiers)
    }

    fn dispatch_on(ctx: &egui::Context, key: Key, modifiers: Modifiers) -> Vec<Action> {
        let mut input = egui::RawInput::default();
        input.events.push(egui::Event::ModifiersChanged(modifiers));
        input.events.push(egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            // Egui derives this from `keys_down`, ignoring what an integration
            // supplied. A second press on the same Context is therefore the
            // deterministic way to exercise a repeat event.
            repeat: false,
            modifiers,
        });
        ctx.begin_pass(input);
        let actions = ctx.input(pressed);
        let mut output = ctx.end_pass();
        output.textures_delta.clear();
        actions
    }

    /// Two bindings on the same chord means one of them silently never fires.
    #[test]
    fn no_chord_is_bound_twice() {
        let all = bindings();
        for (i, a) in all.iter().enumerate() {
            for b in &all[i + 1..] {
                assert!(
                    !(a.key == b.key && a.mods == b.mods),
                    "{} and {} share a chord",
                    a.describe,
                    b.describe
                );
            }
        }
    }

    /// Every combination of the logical modifiers selects at most one binding.
    /// Only the two symbol keys tolerate Shift/Alt used to type that symbol;
    /// other variants must not fall through to the plain Command action.
    #[test]
    fn modifier_combinations_match_exactly_without_overlap() {
        let all = bindings();
        let mut keys = Vec::new();
        for key in all.iter().map(|binding| binding.key) {
            if !keys.contains(&key) {
                keys.push(key);
            }
        }
        for key in keys {
            for command in [false, true] {
                for shift in [false, true] {
                    for alt in [false, true] {
                        let pressed = Modifiers {
                            command,
                            shift,
                            alt,
                            ..Modifiers::NONE
                        };
                        let actual = dispatch(key, pressed);
                        let expected: Vec<Action> = all
                            .iter()
                            .filter(|binding| {
                                binding.key == key && if matches!(key, Key::Slash | Key::Backslash) {
                                    command
                                } else {
                                    binding.mods == pressed
                                }
                            })
                            .map(|binding| binding.action)
                            .collect();

                        assert_eq!(
                            actual, expected,
                            "unexpected match for {key:?} with {pressed:?}"
                        );
                        assert!(
                            actual.len() <= 1,
                            "{key:?} with {pressed:?} dispatches {actual:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn symbol_shortcuts_accept_layout_modifiers_and_consume_the_event() {
        for (key, action) in [(Key::Slash, Action::ToggleHelp), (Key::Backslash, Action::ToggleWrap)] {
            // Backends set `command` together with the platform's real modifier.
            for platform in [Modifiers::MAC_CMD, Modifiers::CTRL] {
                for shift in [false, true] {
                    for alt in [false, true] {
                        let modifiers = Modifiers { shift, alt, ..CMD.plus(platform) };
                        let ctx = egui::Context::default();
                        let mut input = egui::RawInput::default();
                        input.events.push(egui::Event::Key {
                            key, physical_key: Some(Key::Num7), pressed: true,
                            repeat: false, modifiers,
                        });
                        // A complete shortcut may be released before the next
                        // frame; matching must use the event's modifiers.
                        input.events.push(egui::Event::ModifiersChanged(Modifiers::NONE));
                        ctx.begin_pass(input);
                        assert_eq!(ctx.input(pressed), vec![action], "{key:?} {modifiers:?}");
                        ctx.input_mut(|input| consume(input, action));
                        assert!(!ctx.input(|input| input.key_pressed(key)), "shortcut leaked to the focused widget");
                        let mut output = ctx.end_pass();
                        output.textures_delta.clear();

                        assert!(dispatch(key, Modifiers { shift, alt, ..Modifiers::NONE }).is_empty(),
                            "typing {key:?} must not dispatch a shortcut");
                    }
                }
            }
        }
    }

    #[test]
    fn standard_shortcut_variants_dispatch_only_the_intended_action() {
        let cases = [
            (Key::O, CMD, Action::OpenFile),
            (Key::W, CMD, Action::CloseWindow),
            (Key::F, CMD, Action::Find),
            (Key::W, CMD_SHIFT, Action::RemovePanel),
            (Key::S, CMD, Action::SaveResult),
            (Key::S, CMD_SHIFT, Action::SaveResultAs),
            (Key::Enter, CMD_SHIFT, Action::TakeCurrentDifference),
            (Key::S, CMD_ALT, Action::ToggleSideBySide),
            (Key::L, CMD, Action::ToggleLineNumbers),
            (Key::L, CMD_SHIFT, Action::ToggleWrap),
            (Key::Backslash, CMD, Action::ToggleWrap),
            (Key::Z, CMD, Action::UndoTake),
            (Key::Z, CMD_SHIFT, Action::RedoTake),
        ];
        for (key, mods, expected) in cases {
            let actual = dispatch(key, mods);
            assert_eq!(actual, vec![expected], "wrong action for {key:?} {mods:?}");
        }

        let all = bindings();
        let unsupported = CMD_ALT.plus(Modifiers::SHIFT);
        assert!(
            all.iter()
                .all(|binding| binding.key != Key::S || !unsupported.matches_exact(binding.mods)),
            "Command+Option+Shift+S must not fall through to another S binding"
        );
    }

    #[test]
    fn wrap_aliases_dispatch_once_and_are_all_consumed() {
        for platform in [Modifiers::MAC_CMD, Modifiers::CTRL] {
            let ctx = egui::Context::default();
            let mut input = egui::RawInput::default();
            for (key, modifiers) in [(Key::L, CMD_SHIFT), (Key::Backslash, CMD)] {
                input.events.push(egui::Event::Key {
                    key, physical_key: None, pressed: true, repeat: false,
                    modifiers: modifiers.plus(platform),
                });
            }
            ctx.begin_pass(input);
            assert_eq!(ctx.input(pressed), vec![Action::ToggleWrap]);
            ctx.input_mut(|input| consume(input, Action::ToggleWrap));
            assert!(!ctx.input(|input| input.key_pressed(Key::L)));
            assert!(!ctx.input(|input| input.key_pressed(Key::Backslash)));
            let mut output = ctx.end_pass();
            output.textures_delta.clear();
        }
    }

    #[test]
    fn shortcuts_in_one_frame_keep_the_order_of_their_first_press() {
        let next = (Key::ArrowDown, CMD_ALT);
        let take = (Key::Enter, CMD_SHIFT);
        let save = (Key::S, CMD);
        for (chords, expected) in [
            ([next, take], [Action::NextChange, Action::TakeCurrentDifference]),
            ([take, next], [Action::TakeCurrentDifference, Action::NextChange]),
            ([take, save], [Action::TakeCurrentDifference, Action::SaveResult]),
            ([save, take], [Action::SaveResult, Action::TakeCurrentDifference]),
        ] {
            let ctx = egui::Context::default();
            let mut input = egui::RawInput::default();
            for (key, modifiers) in chords {
                for pressed in [true, false] {
                    input.events.push(egui::Event::Key {
                        key, modifiers, pressed, physical_key: None, repeat: false,
                    });
                }
            }
            ctx.begin_pass(input);
            assert_eq!(ctx.input(pressed), expected);
            ctx.end_pass().textures_delta.clear();
        }
    }

    #[test]
    fn full_shortcut_chords_keep_the_modifiers_from_the_key_event() {
        for binding in bindings() {
            let ctx = egui::Context::default();
            let mut input = egui::RawInput::default();
            input.events.push(egui::Event::ModifiersChanged(binding.mods));
            for pressed in [true, false] {
                input.events.push(egui::Event::Key {
                    key: binding.key, physical_key: None, pressed, repeat: false,
                    modifiers: binding.mods,
                });
            }
            input.events.push(egui::Event::ModifiersChanged(Modifiers::NONE));
            ctx.begin_pass(input);
            assert_eq!(ctx.input(|input| input.modifiers), Modifiers::NONE);
            assert_eq!(ctx.input(pressed), vec![binding.action], "{} was released in the same frame", binding.describe);
            ctx.input_mut(|input| consume(input, binding.action));
            assert!(!ctx.input(|input| input.key_pressed(binding.key)), "{} leaked to the focused widget", binding.describe);
            let mut output = ctx.end_pass();
            output.textures_delta.clear();

            let mut release = egui::RawInput::default();
            release.events.push(egui::Event::Key {
                key: binding.key, physical_key: None, pressed: false, repeat: false,
                modifiers: binding.mods,
            });
            ctx.begin_pass(release);
            assert!(ctx.input(pressed).is_empty(), "a key release dispatched {}", binding.describe);
            let mut output = ctx.end_pass();
            output.textures_delta.clear();
        }
    }

    /// Every action must be reachable, and every chord must be documented.
    #[test]
    fn every_binding_is_listed_in_the_help() {
        let rows = help_rows();
        for b in bindings() {
            assert!(
                rows.iter().any(|r| r.label == b.label()),
                "{} has no help row",
                b.describe
            );
        }
    }

    /// Written out in full, because the labels are made from the keys: the
    /// list says whether the rules that make them still read the way they should.
    #[test]
    fn every_chord_is_spelled_the_way_each_platform_writes_it() {
        let spelled = [
            (Action::OpenFile, "⌘O", "Ctrl+O"),
            (Action::CloseWindow, "⌘W", "Ctrl+W"),
            (Action::Quit, "⌘Q", "Ctrl+Q"),
            (Action::Compare, "⌘Enter", "Ctrl+Enter"),
            (Action::Find, "⌘F", "Ctrl+F"),
            (Action::NextMatch, "⌘G", "Ctrl+G"),
            (Action::PreviousMatch, "⌘⇧G", "Ctrl+Shift+G"),
            (Action::NextChange, "⌘⌥↓", "Ctrl+Alt+Down"),
            (Action::PreviousChange, "⌘⌥↑", "Ctrl+Alt+Up"),
            (Action::GoToDiff, "⌘D", "Ctrl+D"),
            (Action::MakeReference, "⌘R", "Ctrl+R"),
            (Action::SwapSides, "⌘⇧R", "Ctrl+Shift+R"),
            (Action::AddPanel, "⌘N", "Ctrl+N"),
            (Action::RemovePanel, "⌘⇧W", "Ctrl+Shift+W"),
            (Action::PasteIntoNewPanel, "⌘⇧V", "Ctrl+Shift+V"),
            (Action::ToggleSideBySide, "⌘⌥S", "Ctrl+Alt+S"),
            (Action::ToggleLineNumbers, "⌘L", "Ctrl+L"),
            (Action::ToggleWrap, "⌘⇧L", "Ctrl+Shift+L"),
            (Action::ToggleWrap, "⌘\\", "Ctrl+\\"),
            (Action::ToggleSettings, "⌘,", "Ctrl+,"),
            (Action::ToggleHelp, "⌘/", "Ctrl+/"),
            (Action::SaveResult, "⌘S", "Ctrl+S"),
            (Action::SaveResultAs, "⌘⇧S", "Ctrl+Shift+S"),
            (Action::TakeCurrentDifference, "⌘⇧Enter", "Ctrl+Shift+Enter"),
            (Action::UndoTake, "⌘Z", "Ctrl+Z"),
            (Action::RedoTake, "⌘⇧Z", "Ctrl+Shift+Z"),
            (Action::ShowDiff(0), "⌘1…6", "Ctrl+1…6"),
            (Action::ShowDiff(1), "⌘1…6", "Ctrl+1…6"),
            (Action::ShowDiff(2), "⌘1…6", "Ctrl+1…6"),
            (Action::ShowDiff(3), "⌘1…6", "Ctrl+1…6"),
            (Action::ShowDiff(4), "⌘1…6", "Ctrl+1…6"),
            (Action::ShowDiff(5), "⌘1…6", "Ctrl+1…6"),
        ];
        let bound: Vec<_> = bindings().iter().map(|b| (b.action, b.mac.as_str(), b.other.as_str())).collect();
        assert_eq!(bound, spelled);
    }

    #[test]
    fn compare_chord_uses_only_bundled_font_safe_glyphs() {
        let compare = bindings()
            .iter()
            .find(|binding| binding.action == Action::Compare)
            .expect("compare has a binding");
        assert_eq!(compare.mac, "⌘Enter");
        assert_eq!(compare.other, "Ctrl+Enter");
        assert!(!compare.mac.contains('⏎'));
        assert_eq!(compare_label(), compare.label());
    }

    /// A tooltip that names a chord the keymap does not bind teaches a key that
    /// does nothing. Each hint ends in the chord its toggle's binding answers to.
    #[test]
    fn view_hints_name_the_chord_that_toggles_them() {
        let all = bindings();
        for (hint, action) in [
            (side_by_side_hint(), Action::ToggleSideBySide),
            (line_numbers_hint(), Action::ToggleLineNumbers),
            (wrap_hint(), Action::ToggleWrap),
        ] {
            assert!(
                all.iter()
                    .any(|b| b.action == action && hint.ends_with(&format!("  {}", b.label()))),
                "{hint:?} does not end in a chord bound to {action:?}"
            );
        }
    }

    #[test]
    fn holding_the_take_chord_does_not_take_successive_differences() {
        let ctx = egui::Context::default();
        assert_eq!(
            dispatch_on(&ctx, Key::Enter, CMD_SHIFT),
            vec![Action::TakeCurrentDifference]
        );
        assert!(dispatch_on(&ctx, Key::Enter, CMD_SHIFT).is_empty());
    }

    /// The number keys are a block: one help row, one per selectable panel.
    #[test]
    fn panel_selection_covers_the_panel_limit() {
        let n = bindings()
            .iter()
            .filter(|b| matches!(b.action, Action::ShowDiff(_)))
            .count();
        assert_eq!(n, crate::app::MAX_PANELS, "every panel that can be opened needs a chord");
    }

    /// Bindings all carry a modifier, so typing into a panel cannot trigger one.
    #[test]
    fn no_binding_is_a_bare_keypress() {
        for b in bindings() {
            assert!(b.mods.command, "{} would fire while typing", b.describe);
        }
    }

    /// ⌘⌫ is "delete to the start of the line" in every macOS text field, and
    /// the panels *are* text fields. It used to clear a panel outright, with no
    /// undo and an ambiguous target; clearing now lives in the panel's own menu.
    ///
    /// ⌘Z is the one exception, and only because `App::capture_keys` leaves it to
    /// the text field that has focus: inside a panel it is still that field's own
    /// undo. Over the diff, where egui has nothing bound and users press it anyway,
    /// it undoes a take, and in the result's editor too while there are takes.
    #[test]
    fn no_binding_collides_with_a_standard_text_editing_chord() {
        let reserved = [
            (Key::Backspace, CMD),
            (Key::A, CMD),
            (Key::C, CMD),
            (Key::V, CMD),
            (Key::X, CMD),
            (Key::Z, CMD),
            (Key::Z, CMD_SHIFT),
        ];
        for b in bindings() {
            if matches!(b.action, Action::UndoTake | Action::RedoTake) {
                continue;
            }
            assert!(
                !reserved.iter().any(|(k, m)| *k == b.key && *m == b.mods),
                "{} steals a text-editing chord",
                b.describe
            );
        }
    }

    #[test]
    fn macos_ctrl_cmd_and_key_repeat_and_paste_guard_behave_safely() {
        // ⌃⌘F (mac_cmd + ctrl) must not match ⌘F (S16).
        let ctrl_cmd = Modifiers { command: true, mac_cmd: true, ctrl: true, ..Modifiers::NONE };
        assert!(dispatch(Key::F, ctrl_cmd).is_empty());

        // Repeating non-navigation actions (e.g. ⌘N, ⌘⇧W) must be ignored (S18),
        // while navigation actions (⌘⌥↓) may repeat. egui only keeps `repeat: true`
        // when the key is already held from an earlier pass.
        let repeat_dispatch = |key: Key, modifiers: Modifiers| {
            let ctx = egui::Context::default();
            let mut first = egui::RawInput::default();
            first.events.push(egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            });
            ctx.begin_pass(first);
            let _ = ctx.input(pressed);
            ctx.end_pass().textures_delta.clear();

            let mut second = egui::RawInput::default();
            second.events.push(egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: true,
                modifiers,
            });
            ctx.begin_pass(second);
            let actions = ctx.input(pressed);
            ctx.end_pass().textures_delta.clear();
            actions
        };
        assert!(repeat_dispatch(Key::N, CMD).is_empty());
        assert!(repeat_dispatch(Key::W, CMD_SHIFT).is_empty());
        assert_eq!(repeat_dispatch(Key::ArrowDown, CMD_ALT), vec![Action::NextChange]);

        // Holding ⌘⇧ for another key (e.g. ⌘⇧Z) and then pressing plain ⌘V
        // must not trigger PasteIntoNewPanel (S24).
        let mut pastes = PanelPastes::default();
        let mut first = egui::RawInput::default();
        first.events.push(egui::Event::ModifiersChanged(CMD_SHIFT));
        first.events.push(egui::Event::Key {
            key: Key::Z,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: CMD_SHIFT,
        });
        pastes.claim(&mut first, CMD_SHIFT, true);
        assert!(pastes.take().is_empty());

        let mut second = egui::RawInput::default();
        second.events.push(egui::Event::ModifiersChanged(CMD));
        second.events.push(egui::Event::Paste("plain paste".into()));
        pastes.claim(&mut second, CMD, true);
        assert!(pastes.take().is_empty());
        assert!(second.events.iter().any(|e| matches!(e, egui::Event::Paste(_))));
    }
}
