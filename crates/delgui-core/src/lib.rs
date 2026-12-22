//! Frontend-agnostic core: invoke `delta`, parse what it prints.
//!
//! Everything here is deliberately free of any GUI dependency so the egui
//! frontend and a terminal (ratatui) one could share it.
//!
//! [`comparison::compare`] runs the complete comparison. [`Delta::diff`] runs
//! `git diff --no-index` over two [`Input`]s, [`Delta::render_patch`] pipes
//! that patch through delta under the given [`Options`], and [`ansi::parse`]
//! turns what delta prints into styled [`Line`]s. [`merge`] reads the same
//! patch as [`Hunk`]s a buffer can be assembled from; [`config`] reports what
//! the user's gitconfig already tells delta, [`fit`] is how much of a long line
//! is drawn, [`language`] guesses a syntax for a paste, and [`watch`] follows
//! files on disk.

pub mod ansi;
pub mod comparison;
pub mod config;
pub mod delta;
pub mod fit;
pub mod language;
mod markers;
pub mod merge;
mod process;
mod programs;
pub mod watch;

pub use ansi::{Color, Line, Span, Style};
pub use delta::{Appearance, Delta, DeltaError, Input, Options};
pub use merge::Hunk;
