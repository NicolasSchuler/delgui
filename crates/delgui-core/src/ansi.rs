//! Parser for the ANSI subset `delta` emits.
//!
//! Empirically (see `docs/research.md`), across every rendering mode delta
//! supports it emits exactly three things: SGR (`ESC[..m`) in 4-bit, 256-colour
//! and 24-bit forms, EL (`ESC[K`) to extend the current background to the end of
//! the line, and OSC 8 hyperlinks. No cursor motion, no scroll regions, no
//! alternate screen. That is why this is a span parser and not a terminal.

use anstyle_parse::{DefaultCharAccumulator, Params, Parser, Perform};

/// A colour as delta named it, before any palette has been applied.
///
/// Resolving it is the frontend's job, because indices 0-15 are the terminal's
/// own theme colours: delta uses them for structural elements such as hunk
/// rules and line numbers, and a GUI has to supply them from its own theme.
/// Keeping the index rather than guessing an RGB value here is what lets it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Color {
    /// 4-bit and 256-colour palette entries, both normalised to a palette index.
    ///
    /// SGR 30-37 and 40-47 become 0-7, the bright 90-97 and 100-107 become
    /// 8-15, and `38;5;n`/`48;5;n` are `n` as given, so all three forms share
    /// the xterm 256-colour index space.
    Indexed(u8),
    /// A 24-bit `38;2;r;g;b` or `48;2;r;g;b` colour, as red, green and blue.
    ///
    /// delta emits these only when `COLORTERM=truecolor` is set. A GUI process
    /// has no `COLORTERM`, and without it delta silently falls back to
    /// [`Indexed`](Self::Indexed) 256-colour approximations.
    Rgb(u8, u8, u8),
}

/// The SGR attributes in force when a span's text was printed.
///
/// Only what delta actually emits is tracked. `Style::default()` is the state
/// after `ESC[0m` or a bare `ESC[m`: terminal-default colours, no attributes.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Style {
    /// Foreground as delta emitted it; `None` means the terminal default (SGR
    /// 39, or a reset), which the frontend maps to its own text colour.
    pub fg: Option<Color>,
    /// Background as delta emitted it; `None` means none at all (SGR 49, or a
    /// reset), so whatever the diff is drawn on shows through. An `ESC[K`
    /// copies this into [`Line::fill_to_eol`].
    pub bg: Option<Color>,
    /// SGR 1. SGR 22 clears it together with [`dim`](Self::dim), because the
    /// two share a single "normal intensity" reset.
    pub bold: bool,
    /// SGR 2, faint text. Cleared by SGR 22 along with [`bold`](Self::bold).
    pub dim: bool,
    /// SGR 3, cleared by SGR 23.
    pub italic: bool,
    /// SGR 4, cleared by SGR 24.
    pub underline: bool,
    /// SGR 7, reverse video: draw with [`fg`](Self::fg) and [`bg`](Self::bg)
    /// swapped.
    ///
    /// The swap is left to the renderer rather than done here, because when
    /// `bg` is `None` the new foreground has to be whatever the text is drawn
    /// on, and only the frontend knows that colour.
    pub reverse: bool,
    /// SGR 9, strikethrough; cleared by SGR 29.
    pub strike: bool,
}

/// A run of text printed under one [`Style`] and one hyperlink target.
///
/// A new span starts at every SGR, `ESC[K` or OSC 8 sequence, even one that
/// changes nothing, and nothing merges them afterwards: neighbouring spans can
/// carry identical styles.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Span {
    /// The printed characters: never empty, and never an escape or a newline.
    ///
    /// A tab arrives as a literal `\t`; a carriage return is dropped.
    pub text: String,
    /// The attributes in force for every character of [`text`](Self::text).
    pub style: Style,
    /// Target of the enclosing OSC 8 hyperlink, if any (`--hyperlinks`).
    pub link: Option<String>,
}

/// One row of delta's output, as the styled spans between two newlines.
///
/// One `Line` is one row on screen: delta has already wrapped long lines to
/// `--width`, so a renderer that wraps them again breaks the column layout.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Line {
    /// The row's text in print order.
    ///
    /// Empty for a blank row, but empty spans alone do not make one: a changed
    /// empty line still carries the [`fill_to_eol`](Self::fill_to_eol) that
    /// paints its background, which is why [`body_range`] and
    /// [`merge::locate`](crate::merge::locate) test both.
    pub spans: Vec<Span>,
    /// Background to paint from the last span to the right edge, set by `ESC[K`.
    ///
    /// delta uses this so that a removed/added line's colour reaches the edge of
    /// the terminal regardless of how long the text is. A renderer that ignores
    /// it produces ragged diff backgrounds, which is the most visible way to get
    /// delta's output subtly wrong.
    pub fill_to_eol: Option<Color>,
}

impl Line {
    /// The row's text with every style dropped: its spans concatenated.
    ///
    /// This is the row as it reads when copied out of a terminal --
    /// `parsing_preserves_visible_text_exactly` pins it to delta's output with
    /// the escapes stripped -- and [`fill_to_eol`](Self::fill_to_eol)
    /// contributes nothing to it, being a colour rather than characters.
    pub fn plain_text(&self) -> String {
        self.spans.iter().map(|s| s.text.as_str()).collect()
    }
}

/// The rows delta actually drew, without the blank line it prints between
/// files.
///
/// There is only ever one "file" in a two-buffer comparison and the app draws
/// its own headers, so a leading empty row is just the diff starting one line
/// too low. It lives here rather than in a frontend because it is a fact about
/// delta's output, and because it has to be the *only* place that decides where
/// the body starts: `merge::locate` reports row indices into this slice, and a
/// second trim applied afterwards would silently shift every one of them.
pub fn body_range(lines: &[Line]) -> std::ops::Range<usize> {
    let blank = |l: &Line| l.spans.is_empty() && l.fill_to_eol.is_none();
    let start = lines.iter().position(|l| !blank(l)).unwrap_or(lines.len());
    let end = lines
        .iter()
        .rposition(|l| !blank(l))
        .map_or(start, |i| i + 1);
    start..end
}

/// The lines `body_range` selects.
pub fn body(lines: &[Line]) -> &[Line] {
    &lines[body_range(lines)]
}

/// Parse delta's stdout into styled lines.
///
/// Every `\n` ends a [`Line`], and a final row without one is kept if it has
/// any content. Sequences the parser does not recognise are dropped;
/// [`parse_reporting_unknown`] is the same parse with the unrecognised SGR,
/// CSI and ESC sequences listed.
///
/// # Examples
///
/// ```
/// use delgui_core::ansi::{Color, parse};
///
/// let lines = parse(b"\x1b[32mok\x1b[0m done\n\x1b[48;2;0;40;0m+x\x1b[K\n");
/// assert_eq!(lines.len(), 2);
/// assert_eq!(lines[0].plain_text(), "ok done");
/// assert_eq!(lines[0].spans[0].style.fg, Some(Color::Indexed(2)));
/// // `ESC[K` carries the background in force out to the right edge.
/// assert_eq!(lines[1].fill_to_eol, Some(Color::Rgb(0, 40, 0)));
/// ```
pub fn parse(bytes: &[u8]) -> Vec<Line> {
    let mut parser = Parser::<DefaultCharAccumulator>::new();
    let mut sink = Sink::default();
    for &b in bytes {
        parser.advance(&mut sink, b);
    }
    sink.finish()
}

#[derive(Default)]
struct Sink {
    lines: Vec<Line>,
    current: Line,
    pending: String,
    style: Style,
    link: Option<String>,
    /// Escapes we did not recognise. The research predicts this stays empty;
    /// `parse_reporting_unknown` exists so a regression shows up as a test failure
    /// rather than as silently mis-rendered output.
    unknown: Vec<String>,
}

/// A colon form is one group. Only the semicolon form takes parameters from
/// subsequent groups. anstyle-parse yields zero for the empty colour space.
fn extended_colour<'a>(sub: &[u16], groups: &mut impl Iterator<Item = &'a [u16]>) -> Option<Color> {
    let mut next = || match groups.next()? {
        [value] => Some(*value),
        _ => None,
    };
    let (r, g, b) = match *sub {
        [2, r, g, b] | [2, 0, r, g, b] => (r, g, b),
        [5, index] => return Some(Color::Indexed(index.try_into().ok()?)),
        [] => match next()? {
            2 => (next()?, next()?, next()?),
            5 => return Some(Color::Indexed(next()?.try_into().ok()?)),
            _ => return None,
        },
        _ => return None,
    };
    Some(Color::Rgb(r.try_into().ok()?, g.try_into().ok()?, b.try_into().ok()?))
}

impl Sink {
    fn flush_span(&mut self) {
        if self.pending.is_empty() {
            return;
        }
        self.current.spans.push(Span {
            text: std::mem::take(&mut self.pending),
            style: self.style,
            link: self.link.clone(),
        });
    }

    fn newline(&mut self) {
        self.flush_span();
        self.lines.push(std::mem::take(&mut self.current));
    }

    fn finish(mut self) -> Vec<Line> {
        self.flush_span();
        if !self.current.spans.is_empty() || self.current.fill_to_eol.is_some() {
            self.lines.push(std::mem::take(&mut self.current));
        }
        self.lines
    }

    fn sgr(&mut self, params: &Params) {
        if params.is_empty() {
            self.style = Style::default();
            return;
        }
        let mut groups = params.iter();
        while let Some(group) = groups.next() {
            let Some((&code, sub)) = group.split_first() else { continue };
            match code {
                38 | 48 => match extended_colour(sub, &mut groups) {
                    Some(c) if code == 38 => self.style.fg = Some(c),
                    Some(c) => self.style.bg = Some(c),
                    None => self.unknown.push(format!("SGR {params:?}")),
                },
                _ if !sub.is_empty() => self.unknown.push(format!("SGR {group:?}")),
                0 => self.style = Style::default(),
                1 => self.style.bold = true,
                2 => self.style.dim = true,
                3 => self.style.italic = true,
                4 => self.style.underline = true,
                7 => self.style.reverse = true,
                9 => self.style.strike = true,
                22 => {
                    self.style.bold = false;
                    self.style.dim = false;
                }
                23 => self.style.italic = false,
                24 => self.style.underline = false,
                27 => self.style.reverse = false,
                29 => self.style.strike = false,
                30..=37 => self.style.fg = Some(Color::Indexed((code - 30) as u8)),
                90..=97 => self.style.fg = Some(Color::Indexed((code - 90 + 8) as u8)),
                39 => self.style.fg = None,
                40..=47 => self.style.bg = Some(Color::Indexed((code - 40) as u8)),
                100..=107 => self.style.bg = Some(Color::Indexed((code - 100 + 8) as u8)),
                49 => self.style.bg = None,
                other => self.unknown.push(format!("SGR {other}")),
            }
        }
    }
}

impl Perform for Sink {
    fn print(&mut self, c: char) {
        self.pending.push(c);
    }

    fn execute(&mut self, byte: u8) {
        match byte {
            b'\n' => self.newline(),
            b'\r' => {}
            b'\t' => self.pending.push('\t'),
            _ => {}
        }
    }

    fn csi_dispatch(&mut self, params: &Params, intermediates: &[u8], ignore: bool, action: u8) {
        if ignore || !intermediates.is_empty() {
            self.unknown.push(format!("CSI ? {}", action as char));
            return;
        }
        match action {
            b'm' => {
                self.flush_span();
                self.sgr(params);
            }
            b'K' => {
                // Erase-in-line. delta only ever emits EL(0) ("to end of line"),
                // which means: paint the current background out to the edge.
                let mode = params.iter().next().and_then(|group| group.first().copied()).unwrap_or(0);
                if mode != 0 || params.len() > 1 {
                    self.unknown.push(format!("CSI {params:?} K"));
                    return;
                }
                self.flush_span();
                self.current.fill_to_eol = self.style.bg;
            }
            other => self.unknown.push(format!("CSI {}", other as char)),
        }
    }

    fn osc_dispatch(&mut self, params: &[&[u8]], _bell_terminated: bool) {
        // OSC 8 ; params ; URI  -- an empty URI closes the hyperlink. URIs can
        // contain `;`, which anstyle-parse splits into further `params` slices.
        if params.first().map(|p| p == b"8").unwrap_or(false) {
            self.flush_span();
            let rest = params.get(2..).unwrap_or_default();
            if rest.iter().any(|part| !part.is_empty()) {
                let mut uri = String::new();
                for (index, part) in rest.iter().enumerate() {
                    if index > 0 {
                        uri.push(';');
                    }
                    uri.push_str(&String::from_utf8_lossy(part));
                }
                self.link = Some(uri);
            } else {
                self.link = None;
            }
        } else {
            let kind = params.first().map(|p| String::from_utf8_lossy(p)).unwrap_or_default();
            self.unknown.push(format!("OSC {kind}"));
        }
    }

    fn esc_dispatch(&mut self, _intermediates: &[u8], _ignore: bool, byte: u8) {
        // ST (`ESC \\`) terminates an OSC 8 hyperlink. anstyle-parse delivers the
        // OSC payload first and then hands us the terminator, so seeing it here
        // is normal rather than an unhandled escape.
        if byte == b'\\' {
            return;
        }
        self.unknown.push(format!("ESC {}", byte as char));
    }
}

/// Parse, and additionally report anything the parser did not understand.
///
/// Used by the fidelity tests: an empty `Vec<String>` is the guarantee that
/// this parser covers everything the installed delta emits.
pub fn parse_reporting_unknown(bytes: &[u8]) -> (Vec<Line>, Vec<String>) {
    let mut parser = Parser::<DefaultCharAccumulator>::new();
    let mut sink = Sink::default();
    for &b in bytes {
        parser.advance(&mut sink, b);
    }
    let unknown = std::mem::take(&mut sink.unknown);
    (sink.finish(), unknown)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colour_groups_preserve_components_attributes_and_resets() {
        for colours in [
            "38;2;11;22;33;48;2;44;55;66",
            "38:2:11:22:33;48:2:44:55:66",
            "38:2::11:22:33;48:2::44:55:66",
        ] {
            let input = format!("\x1b[1;{colours};4mA\x1b[K\x1b[39;48:5:123mB\x1b[mC");
            let (lines, unknown) = parse_reporting_unknown(input.as_bytes());
            assert!(unknown.is_empty(), "{colours} {unknown:?}");
            let spans = &lines[0].spans;
            let style = Style {
                bold: true, underline: true,
                fg: Some(Color::Rgb(11, 22, 33)), bg: Some(Color::Rgb(44, 55, 66)),
                ..Style::default()
            };
            assert_eq!(spans[0].style, style, "{colours}");
            assert_eq!(lines[0].fill_to_eol, style.bg);
            assert_eq!(spans[1].style, Style { fg: None, bg: Some(Color::Indexed(123)), ..style });
            assert_eq!(spans[2].style, Style::default());
        }
    }

    #[test]
    fn attribute_resets_keep_the_link_until_its_own_terminator() {
        let input = b"\x1b]8;;file:///example.rs\x1b\\\x1b[1;2;3;4;7;9;32;45mA\
                      \x1b[22;23;24;27;29;39;49mB\x1b]8;;\x1b\\\tC\r\n";
        let (lines, unknown) = parse_reporting_unknown(input);
        assert!(unknown.is_empty());
        assert_eq!(lines[0].plain_text(), "AB\tC");
        let spans = &lines[0].spans;
        assert_eq!(spans[0].style, Style {
            fg: Some(Color::Indexed(2)), bg: Some(Color::Indexed(5)),
            bold: true, dim: true, italic: true, underline: true, reverse: true, strike: true,
        });
        assert_eq!(spans[1].style, Style::default());
        assert_eq!(spans[0].link.as_deref(), Some("file:///example.rs"));
        assert_eq!(spans[1].link, spans[0].link);
        assert_eq!(spans[2].link, None);
    }

    #[test]
    fn malformed_colours_do_not_wrap_or_leak_attributes() {
        for malformed in [
            "38:2:1:2", "38;2;256;1;2", "48:5:256", "48;5", "38:2:8:1:2:3", "38;9", "48;5;1:2",
        ] {
            let input = format!("\x1b[91;104m\x1b[{malformed}mX\x1b[38;5;7mY");
            let (lines, unknown) = parse_reporting_unknown(input.as_bytes());
            assert_eq!(unknown.len(), 1, "{malformed}");
            let original = Style {
                fg: Some(Color::Indexed(9)), bg: Some(Color::Indexed(12)), ..Style::default()
            };
            assert_eq!(lines[0].spans[0].style, original, "{malformed}");
            assert_eq!(lines[0].spans[1].style, Style { fg: Some(Color::Indexed(7)), ..original });
        }
    }

    /// A changed empty line is drawn as background and nothing else. As the last
    /// line of the output it may lack its newline.
    #[test]
    fn an_unterminated_row_that_is_only_background_is_kept() {
        let lines = parse(b"\x1b[41m\x1b[0K");
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].fill_to_eol, Some(Color::Indexed(1)));
        assert!(parse(b"\x1b[41m").is_empty(), "a colour alone draws nothing");
    }

    #[test]
    fn hyperlink_uri_with_semicolons_is_preserved_and_other_osc_and_el_are_reported() {
        let (lines, unknown) = parse_reporting_unknown(b"\x1b]8;;file:///tmp/a;b;c.rs\x1b\\link\x1b]8;;\x1b\\");
        assert!(unknown.is_empty());
        assert_eq!(lines[0].spans[0].link.as_deref(), Some("file:///tmp/a;b;c.rs"));

        let (_, unknown) = parse_reporting_unknown(b"\x1b]0;title\x07\x1b[2K");
        assert_eq!(unknown.len(), 2, "{unknown:?}");
    }
}
