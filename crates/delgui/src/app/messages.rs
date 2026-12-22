//! What went wrong, and what the window can do about it.
//!
//! Every failure is kept with what it is about, so that success at one thing
//! never hides failure at another. Some of them last: a comparison that cannot be
//! drawn, a file that cannot be read, what delta said about the diff on screen.
//! They live where they happened, `App::standing` reads them in every frame, and
//! each goes when it stops being true. Others are over the moment they happen: a
//! save, an open, a paste. Their outcome is reported here and stays until the same
//! thing succeeds, until `App::is_over`, or until the reader closes it.

use std::cmp::Reverse;
use std::io::Write as _;
use std::path::PathBuf;

use super::{App, DestructiveAction, DocumentId, MAX_PANELS, PANELS_FULL, SaveAction, panel_limit_notice};
use crate::desktop;
use crate::ui::Tone;

/// What a message is about. A subject has one message at a time, so a later
/// success takes back the failure it repairs and no other.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum About {
    /// Said once, with nothing that could settle it. The only subject that can
    /// have several messages.
    Note,
    /// A file that was to replace this document.
    Open(DocumentId),
    /// Files that had no panel to go to.
    Placing,
    /// Text that did not get into a panel, because it was too much or none.
    Paste,
    /// A pasted text that found every panel in use.
    RoomForText,
    /// A result that did.
    RoomForResult,
    /// A difference that could not be taken, or not be given back.
    Take,
    /// A save while there was no result.
    NoResult,
    /// Saving this result.
    Save(DocumentId),
    /// Saving a copy of this result beside Git's file.
    Export(DocumentId),
    /// Saving a copy of what another program wrote to Git's file.
    DiskCopy,
    Preferences,
    /// A file that cannot be followed.
    Follow(PathBuf),
    /// Following files at all.
    Watching,
    /// A search without a diff to search.
    Search,
    /// The view controls that overrule the gitconfig.
    Gitconfig,

    // The lasting ones, see `App::standing`.
    /// What is left to do for Git, or why it cannot be done here.
    Merge,
    /// The comparison of the panels as they are now.
    Comparison,
    /// The file behind this document.
    File(DocumentId),
    /// What cannot be offered for the diff on screen.
    Diff,
    /// What delta said while it drew that diff.
    Delta,
    /// The lists of themes and presets.
    Catalogs,
}

impl About {
    /// Whether the same words come back by themselves: delta repeats a warning
    /// with every comparison, and preferences that could not be saved are tried
    /// again twice a minute. Once closed, they stay closed.
    fn repeats(&self) -> bool {
        matches!(self, Self::Delta | Self::Preferences)
    }
}

/// The one thing the window can do about a message, offered as its button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Remedy {
    /// Draw the comparison that failed.
    TryAgain,
    /// Bring the comparison on screen up to date.
    CompareAgain,
    /// Read the file behind this document again.
    Reload(DocumentId),
    /// Choose another file for the result.
    SaveElsewhere,
    /// Choose a file for a panel that is free.
    OpenInOtherPanel,
    /// Ask delta and git for the lists of themes and presets again.
    ListAgain,
    CloseWindow,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Message {
    pub(super) about: About,
    pub(super) tone: Tone,
    pub(super) text: String,
    pub(super) remedy: Option<Remedy>,
}

struct Entry {
    message: Message,
    /// Read from the window's state, which also takes it back.
    standing: bool,
    closed: bool,
}

#[derive(Default)]
pub(super) struct Messages {
    /// Oldest first.
    entries: Vec<Entry>,
}

impl Messages {
    /// Say how something that is over came out.
    pub(super) fn report(&mut self, about: About, tone: Tone, text: impl Into<String>, remedy: Option<Remedy>) {
        let message = Message { about, tone, text: text.into(), remedy };
        if message.about.repeats() && self.entries.iter().any(|entry| entry.message == message) {
            return;
        }
        self.entries.retain(|entry| match message.about {
            About::Note => entry.message != message,
            _ => entry.message.about != message.about,
        });
        self.add(message, false);
    }

    /// A paste or an edit would have made a panel larger than it may be.
    pub(super) fn too_large(&mut self) {
        self.report(About::Paste, Tone::Warning, panel_limit_notice(), None);
    }

    /// Take back what was said about something that has now succeeded.
    pub(super) fn settle(&mut self, about: &About) {
        self.entries.retain(|entry| entry.message.about != *about);
    }

    /// Bring the list in line with the window as it is now.
    pub(super) fn refresh(&mut self, standing: Vec<Message>, is_over: impl Fn(&About) -> bool) {
        self.entries.retain(|entry| {
            if entry.standing {
                standing.contains(&entry.message) || (entry.closed && entry.message.about.repeats())
            } else {
                !is_over(&entry.message.about)
            }
        });
        for message in standing {
            if !self.entries.iter().any(|entry| entry.message == message) {
                self.add(message, true);
            }
        }
    }

    /// What is still to be read: the most severe first, and the most recent
    /// among equals.
    pub(super) fn listed(&self) -> Vec<Message> {
        let mut listed: Vec<Message> = self.entries.iter().rev()
            .filter(|entry| !entry.closed).map(|entry| entry.message.clone()).collect();
        listed.sort_by_key(|message| Reverse(message.tone));
        listed
    }

    pub(super) fn close(&mut self, message: &Message) {
        self.entries.retain_mut(|entry| {
            if entry.message != *message {
                return true;
            }
            entry.closed = true;
            // One that is still true, or comes back by itself, has to be known to
            // stay away.
            entry.standing || entry.message.about.repeats()
        });
        // Cap closed repeating entries so long sessions with varying warnings
        // never grow this list without bound.
        const MAX_CLOSED_REPEATING: usize = 64;
        let mut closed_repeating = self
            .entries
            .iter()
            .filter(|entry| entry.closed && entry.message.about.repeats())
            .count();
        if closed_repeating > MAX_CLOSED_REPEATING {
            self.entries.retain(|entry| {
                if closed_repeating > MAX_CLOSED_REPEATING
                    && entry.closed
                    && entry.message.about.repeats()
                {
                    closed_repeating -= 1;
                    false
                } else {
                    true
                }
            });
        }
    }

    /// The reader asked for another try. What they closed before is news again
    /// if it is still true afterwards.
    pub(super) fn reopen(&mut self) {
        self.entries.retain(|entry| !entry.closed || !entry.standing || entry.message.about.repeats());
    }

    fn add(&mut self, message: Message, standing: bool) {
        if message.tone == Tone::Error {
            log_failure(&message.text);
        }
        self.entries.push(Entry { message, standing, closed: false });
    }
}

/// Say on stderr what went wrong, in one line. Under `git difftool` and `git
/// mergetool` this lands between Git's own prompts, so nothing else goes there.
fn log_failure(reason: &str) {
    let lines: Vec<_> = reason.lines().map(str::trim).filter(|line| !line.is_empty()).collect();
    // Not `eprintln!`: it panics once the terminal delgui was started from is
    // gone, and this runs just when there is something to lose.
    let _ = writeln!(std::io::stderr(), "delgui: {}", lines.join(" "));
}

impl App {
    /// The messages to draw now.
    pub(super) fn current_messages(&mut self) -> Vec<Message> {
        let mut messages = std::mem::take(&mut self.messages);
        messages.refresh(self.standing(), |about| self.is_over(about));
        self.messages = messages;
        self.messages.listed()
    }

    /// What is wrong, or left to do, for as long as it is.
    fn standing(&self) -> Vec<Message> {
        let mut standing = Vec::from_iter(self.merge_status());
        let mut add = |about, tone, text, remedy| standing.push(Message { about, tone, text, remedy });
        // Not while the lists are being asked for again: the answer is then news.
        if !self.preferences.retrying() {
            if !self.preferences.themes_available {
                let text = "Could not list delta themes. Your selection was kept.".into();
                add(About::Catalogs, Tone::Warning, text, Some(Remedy::ListAgain));
            }
            if !self.preferences.config_available {
                let text = "Could not read your Git configuration. Your presets were kept. \
                            Check it with git config --list, then try again.".into();
                add(About::Catalogs, Tone::Warning, text, Some(Remedy::ListAgain));
            }
        }
        if let Some(cached) = self.shown_diff() {
            // Without rows, the card says it where they would be.
            if let Some(problem) = cached.problem.clone().filter(|_| !cached.is_blank()) {
                add(About::Diff, Tone::Warning, problem, None);
            }
            if !cached.warnings.is_empty() {
                let text = format!("delta rendered this with a warning: {}", cached.warnings.join(" "));
                add(About::Delta, Tone::Warning, text, None);
            }
            // Files opened by hand can still be compared, which takes the card
            // that says this off the screen.
            if self.mergetool_load_failed {
                add(About::Merge, Tone::Error, MERGE_UNAVAILABLE.into(), Some(Remedy::CloseWindow));
            }
        }
        for panel in &self.panels {
            if let Some(text) = panel.unreadable() {
                add(About::File(panel.id()), Tone::Error, text, Some(Remedy::Reload(panel.id())));
            }
        }
        if let Some(reason) = self.renders.failure(&self.current_key()) {
            let text = format!("Could not draw this comparison. {reason}");
            add(About::Comparison, Tone::Error, text, Some(Remedy::TryAgain));
        }
        standing
    }

    /// Whether a reported message has stopped being true. Everything that the
    /// window's state cannot answer is settled where it succeeds instead.
    fn is_over(&self, about: &About) -> bool {
        match about {
            About::Open(document) | About::Save(document) | About::Export(document) => {
                !self.panels.iter().any(|panel| panel.id() == *document)
            }
            About::RoomForText => self.free_panel().is_some(),
            About::RoomForResult => self.panels.len() < MAX_PANELS || self.result_panel().is_some(),
            About::NoResult => self.result_panel().is_some(),
            About::Follow(path) => {
                !self.panels.iter().any(|panel| !panel.watch && panel.path.as_ref() == Some(path))
            }
            About::Search => self.shown_diff().is_some_and(|cached| !cached.is_blank()),
            About::Gitconfig => self.preferences.settings.inherit_gitconfig,
            About::Note | About::Placing | About::Paste | About::Take | About::DiskCopy | About::Preferences
            | About::Watching | About::Merge | About::Comparison | About::File(_) | About::Diff | About::Delta
            | About::Catalogs => false,
        }
    }

    pub(super) fn remedy_label(&self, remedy: Remedy) -> &'static str {
        match remedy {
            Remedy::TryAgain | Remedy::ListAgain => "Try again",
            Remedy::CompareAgain => "Compare again",
            Remedy::Reload(_) => "Reload from disk",
            Remedy::SaveElsewhere => self.alternate_result_save_label(),
            Remedy::OpenInOtherPanel => "Open in another panel…",
            Remedy::CloseWindow => "Close window",
        }
    }

    pub(super) fn apply_remedy(&mut self, remedy: Remedy, ctx: &egui::Context) {
        match remedy {
            Remedy::TryAgain | Remedy::CompareAgain => self.compare_now(ctx),
            Remedy::Reload(document) => {
                if let Some(i) = self.panels.iter().position(|panel| panel.id() == document) {
                    self.request_destructive(DestructiveAction::Reload(i));
                }
            }
            Remedy::SaveElsewhere => {
                self.save_result(SaveAction::SaveAs);
            }
            Remedy::OpenInOtherPanel => {
                if let Some(i) = self.free_panel() {
                    if let Some(path) = desktop::choose_file() {
                        self.request_destructive(DestructiveAction::LoadFiles(vec![(i, path)]));
                    }
                } else {
                    self.messages.report(About::RoomForText, Tone::Warning, PANELS_FULL.clone(), None);
                }
            }
            Remedy::ListAgain => self.preferences.retry_catalogs(&self.delta, ctx),
            // Through the same guard as the window's own button.
            Remedy::CloseWindow => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
        }
    }
}

/// Why nothing can be done for Git in this window.
pub(super) const MERGE_UNAVAILABLE: &str =
    "A file from Git could not be read, so this conflict cannot be resolved here. \
     Close the window and start git mergetool again. The conflict stays unresolved.";
