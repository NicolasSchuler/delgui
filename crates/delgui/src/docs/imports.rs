//! What the modules of both crates take from elsewhere, read from their
//! sources, for the rules in `ARCHITECTURE.md`.
//!
//! This knows just enough Rust to find every name by which code can reach
//! another module: `use` in all its forms, and paths written out in the code.
//! Code that exists only in tests is left out. A test may look behind any
//! boundary.

use std::collections::{BTreeMap, BTreeSet};

/// A name from its crate on, such as `["delgui", "app", "files", "atomic_write"]`.
pub(super) type Name = Vec<String>;

#[derive(Clone)]
struct Module {
    /// What the page calls it, such as `app/files`. A module written inside a
    /// file is a part of the file's.
    file: String,
    /// The names it imports, `*` for all of a module, and the paths they stand for.
    imports: Vec<(String, Name)>,
    /// Every path in its code, down to single words: after `use super::*` any
    /// of them can be something that `super` imports.
    mentions: BTreeSet<Name>,
}

/// Every module that is not only for tests, by its full name.
pub(super) struct Sources {
    modules: BTreeMap<Name, Module>,
    /// What the modules in each file take, see [`Self::names`].
    taken: BTreeMap<String, BTreeSet<Name>>,
}

impl Sources {
    /// Both crates, from their root files on. `read` returns the file at a path in
    /// the repository.
    pub(super) fn new(read: impl Fn(&str) -> String) -> Self {
        let mut sources = Self { modules: BTreeMap::new(), taken: BTreeMap::new() };
        for (name, root) in [("delgui_core", "lib"), ("delgui", "main")] {
            sources.add(vec![name.to_owned()], root.to_owned(), &read);
        }
        sources.follow()
    }

    /// The same sources with `code` at the end of `file`, as the page calls it.
    /// Reads only that file again.
    pub(super) fn with(&self, file: &str, code: &str, read: impl Fn(&str) -> String) -> Self {
        let (place, _) = self.modules.iter().find(|(_, module)| module.file == file).expect("a file of the two crates");
        let mut planted = Self { modules: self.modules.clone(), taken: BTreeMap::new() };
        planted.add(place.clone(), file.to_owned(), &|path: &str| format!("{}\n{code}\n", read(path)));
        planted.follow()
    }

    /// Follow every name to where it is from.
    fn follow(mut self) -> Self {
        let files: BTreeSet<&str> = self.modules.values().map(|module| module.file.as_str()).collect();
        self.taken = files.into_iter().map(|file| (file.to_owned(), self.taken_by(file))).collect();
        self
    }

    fn add(&mut self, mut place: Name, file: String, read: &impl Fn(&str) -> String) {
        let source = read(&format!("crates/{}/src/{file}.rs", place[0].replace('_', "-")));
        let tokens = without_tests(&tokens(&source));
        let module = || Module { file: file.clone(), imports: Vec::new(), mentions: BTreeSet::new() };
        self.modules.insert(place.clone(), module());
        let (mut files, mut braces, mut rest) = (Vec::new(), Vec::new(), &tokens[..]);
        let mut before = ["", ""];
        while let [token, behind @ ..] = rest {
            rest = behind;
            match (*token, behind) {
                ("mod", [name, ";", ..]) => files.push([&place[..], &[(*name).to_owned()]].concat()),
                ("mod", [name, "{", behind @ ..]) => {
                    place.push((*name).to_owned());
                    self.modules.insert(place.clone(), module());
                    braces.push(true);
                    rest = behind;
                }
                ("{", _) => braces.push(false),
                ("}", _) => {
                    if braces.pop() == Some(true) {
                        place.pop();
                    }
                }
                ("extern", ["crate", name, "as", alias, ";", behind @ ..]) if is_word(name) && is_word(alias) => {
                    self.modules.get_mut(&place).unwrap().imports.push(((*alias).to_owned(), vec![(*name).to_owned()]));
                    rest = behind;
                }
                ("extern", ["crate", name, ";", behind @ ..]) if is_word(name) => {
                    self.modules.get_mut(&place).unwrap().imports.push(((*name).to_owned(), vec![(*name).to_owned()]));
                    rest = behind;
                }
                ("use", [first, ..]) if *first != "<" => {
                    let imports = &mut self.modules.get_mut(&place).unwrap().imports;
                    rest = import(behind, Vec::new(), imports);
                }
                // Behind a dot or a type in angle brackets is something of its own.
                // A multi-segment path after `>::` (such as `a > ::std::fs::read`)
                // is still a crate-rooted path rather than a single associated item.
                (word, _)
                    if is_word(word)
                        && before[1] != "."
                        && (before != [">", "::"] || matches!(rest, ["::", next, ..] if is_word(next))) =>
                {
                    let mut path = vec![word.to_owned()];
                    while let ["::", next, behind @ ..] = rest && is_word(next) {
                        path.push((*next).to_owned());
                        rest = behind;
                    }
                    self.modules.get_mut(&place).unwrap().mentions.insert(path);
                }
                _ => {}
            }
            before = [before[1], token];
        }
        for place in files {
            let file = place[1..].join("/");
            self.add(place, file, read);
        }
    }

    /// Everything that the module which the page calls `file` takes from
    /// elsewhere, and from its own other parts.
    pub(super) fn names(&self, file: &str) -> impl Iterator<Item = &Name> {
        self.taken.get(file).into_iter().flatten()
    }

    fn taken_by(&self, file: &str) -> BTreeSet<Name> {
        let mut found = BTreeSet::new();
        for (place, module) in self.modules.iter().filter(|(_, module)| module.file == file) {
            let globs = module.imports.iter().filter(|(name, _)| name == "*");
            let globs: Vec<Name> = globs.filter_map(|(_, path)| self.resolve(place, path, &[])).collect();
            found.extend(module.imports.iter().filter_map(|(_, path)| {
                self.resolve(place, path, &globs).or_else(|| (path.len() == 1).then(|| path.clone()))
            }));
            for path in &module.mentions {
                let name = self.resolve(place, path, &globs);
                // A variable can have the name of a module, and `ui` often does.
                found.extend(name.filter(|name| path.len() > 1 || !self.modules.contains_key(name)));
            }
        }
        found
    }

    /// The module that has `name`, as the page calls it.
    pub(super) fn home(&self, name: &[String]) -> Option<&str> {
        (1..=name.len()).rev().find_map(|length| self.modules.get(&name[..length])).map(|module| module.file.as_str())
    }

    /// Whether `name` is from `other`: a module or one below it, or else a path
    /// in some other crate.
    pub(super) fn is_from(&self, name: &[String], other: &str) -> bool {
        match (self.home(name), name) {
            (Some(home), _) => is_below(home, other),
            // Everything in `std` is also what is in `std::fs`.
            (None, [path @ .., last]) if last == "*" => is_below(&other.replace("::", "/"), &path.join("/")),
            (None, _) => is_below(&name.join("/"), &other.replace("::", "/")),
        }
    }

    /// What the map has to say of the modules that `module` uses, with the ones
    /// below it counted in.
    pub(super) fn arrow(&self, module: &str) -> String {
        let (mut near, mut core) = (BTreeSet::new(), BTreeSet::new());
        let in_core = self.modules.iter().any(|(place, found)| found.file == module && place[0] == "delgui_core");
        for name in self.files().filter(|file| is_below(file, module)).flat_map(|file| self.names(file)) {
            let Some(home) = self.home(name).filter(|home| !is_below(home, module)) else { continue };
            let constant = name.last().is_some_and(|last| !last.contains(char::is_lowercase));
            match (home, module.strip_prefix("app/")) {
                ("app", Some(_)) => {}
                ("app", None) if constant => {
                    near.insert("app constants");
                }
                (home, _) if name[0] == "delgui_core" && !in_core => {
                    core.insert(home);
                }
                (home, below_app) => {
                    near.insert(below_app.and_then(|_| home.strip_prefix("app/")).unwrap_or(home));
                }
            }
        }
        let core = core.into_iter().collect::<Vec<_>>();
        let core = match core[..] {
            [] => None,
            [module] => Some(format!("delgui-core::{module}")),
            _ => Some(format!("delgui-core::{{{}}}", core.join(", "))),
        };
        let uses: Vec<String> = near.into_iter().map(str::to_owned).chain(core).collect();
        if uses.is_empty() { String::new() } else { format!("[-> {}]", uses.join(", ")) }
    }

    pub(super) fn files(&self) -> impl Iterator<Item = &str> {
        self.taken.keys().map(String::as_str)
    }

    /// The full name of what `path` means in the module at `place`, which imports
    /// all of `globs`. A single word that is not imported there has none: it is
    /// the module's own.
    fn resolve(&self, place: &[String], path: &[String], globs: &[Name]) -> Option<Name> {
        let (first, rest) = path.split_first()?;
        let mut name = match first.as_str() {
            "crate" => place[..1].to_vec(),
            "self" => place.to_vec(),
            "super" => place[..place.len() - 1].to_vec(),
            word => match self.look_up(place, word).or_else(|| globs.iter().find_map(|glob| self.look_up(glob, word))) {
                Some(name) => name,
                None if rest.is_empty() => return None,
                None => vec![word.to_owned()],
            },
        };
        for word in rest {
            // What a module only passes on is its own for everyone outside of it.
            // The root of a crate is there to pass things on.
            let sees_imports = place.starts_with(&name) || name.len() == 1;
            match (word.as_str(), sees_imports.then(|| self.look_up(&name, word)).flatten()) {
                ("super", _) => name.truncate(name.len() - 1),
                ("*", _) if self.modules.contains_key(&name) => {}
                (_, Some(found)) => name = found,
                (_, None) => name.push(word.clone()),
            }
        }
        Some(name)
    }

    /// What `word` is in the module at `place`, if that is another module below
    /// it or something it imports.
    fn look_up(&self, place: &[String], word: &str) -> Option<Name> {
        let below = [place, &[word.to_owned()]].concat();
        if self.modules.contains_key(&below) {
            return Some(below);
        }
        let (_, path) = self.modules.get(place)?.imports.iter().find(|(name, _)| name == word)?;
        // `use egui::{self, Ui}` or `extern crate libc as c`: a crate name
        // itself has no local entry, so fall back to the single-word path.
        if path[0] == word {
            Some(path.clone())
        } else {
            self.resolve(place, path, &[]).or_else(|| (path.len() == 1).then(|| path.clone()))
        }
    }
}

/// Add what the `use` before `tokens` imports, one tree of it at a time, and
/// return what is behind the tree.
fn import<'a>(mut tokens: &'a [&'a str], mut path: Name, found: &mut Vec<(String, Name)>) -> &'a [&'a str] {
    loop {
        match tokens {
            ["::", rest @ ..] => tokens = rest,
            ["{", rest @ ..] => {
                tokens = rest;
                while !matches!(tokens, ["}", ..] | []) {
                    tokens = import(tokens, path.clone(), found);
                    tokens = tokens.strip_prefix(&[","]).unwrap_or(tokens);
                }
                return tokens.get(1..).unwrap_or_default();
            }
            [word, "::", rest @ ..] => {
                path.push((*word).to_owned());
                tokens = rest;
            }
            [word, rest @ ..] => {
                // `a::{self}` is `a` itself.
                if *word != "self" || path.is_empty() {
                    path.push((*word).to_owned());
                }
                let (name, rest) = match rest {
                    ["as", name, rest @ ..] => ((*name).to_owned(), rest),
                    _ => (path.last().cloned().unwrap_or_default(), rest),
                };
                found.push((name, path));
                return rest;
            }
            [] => return tokens,
        }
    }
}

/// Whether `path` is `folder` or something in it.
fn is_below(path: &str, folder: &str) -> bool {
    path.strip_prefix(folder).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

fn is_word(token: &str) -> bool {
    token.starts_with(|first: char| first.is_alphabetic() || first == '_')
}

/// The words and signs of `source`, without its comments, strings and numbers.
fn tokens(source: &str) -> Vec<&str> {
    let mut found = Vec::new();
    let mut rest = source;
    while let Some(first) = rest.chars().next() {
        let word = rest.find(|next: char| !next.is_alphanumeric() && next != '_').unwrap_or(rest.len());
        let hashes = rest[word..].len() - rest[word..].trim_start_matches('#').len();
        let raw = ["r", "br", "cr"].contains(&&rest[..word]) && rest[word + hashes..].starts_with('"');
        let until = |start: usize, end: &str| rest[start..].find(end).map_or(rest.len(), |at| start + at + end.len());
        let (length, token) = if rest.starts_with("//") {
            (until(0, "\n"), None)
        } else if rest.starts_with("/*") {
            let bytes = rest.as_bytes();
            let (mut i, mut depth) = (2, 1usize);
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
            (if depth == 0 { i } else { rest.len() }, None)
        } else if raw {
            (until(word + hashes + 1, &format!("\"{}", "#".repeat(hashes))), None)
        } else if rest.starts_with("r#") && rest[2..].starts_with(|c: char| c.is_alphabetic() || c == '_') {
            let ident = rest[2..].find(|next: char| !next.is_alphanumeric() && next != '_').unwrap_or(rest.len() - 2);
            (2 + ident, Some(&rest[2..2 + ident]))
        } else if first == '"' {
            let mut escaped = false;
            let end = rest[1..].find(|next| {
                let ends = next == '"' && !escaped;
                escaped = next == '\\' && !escaped;
                ends
            });
            (end.map_or(rest.len(), |end| end + 2), None)
        } else if rest.starts_with("'\\") {
            (until(3, "'"), None)
        } else if first == '\'' {
            // A letter in quotes, or a lifetime.
            let letter = rest[1..].chars().next().map_or(1, |letter| 1 + letter.len_utf8());
            let name = rest[1..].find(|next: char| !next.is_alphanumeric() && next != '_');
            (if rest[letter..].starts_with('\'') { letter + 1 } else { name.map_or(rest.len(), |end| end + 1) }, None)
        } else if word > 0 {
            (word, (!first.is_numeric()).then_some(&rest[..word]))
        } else if ["::", "..", "->", "=>"].iter().any(|sign| rest.starts_with(sign)) {
            (2, Some(&rest[..2]))
        } else {
            let len = first.len_utf8();
            (len, (!first.is_whitespace()).then_some(&rest[..len]))
        };
        if let Some(token) = token {
            found.push(token);
        }
        rest = &rest[length..];
    }
    found
}

/// Whether `tokens` begins with an attribute that exists only under `cfg(test)`.
fn is_test_attr(tokens: &[&str]) -> bool {
    if tokens.starts_with(&["#", "[", "test", "]"]) || tokens.starts_with(&["#", "[", "cfg", "(", "test", ")"]) {
        return true;
    }
    let Some(rest) = tokens.strip_prefix(&["#", "[", "cfg", "(", "all", "("]) else {
        return false;
    };
    let mut depth = 0usize;
    let mut start = true;
    for (i, &token) in rest.iter().enumerate() {
        match token {
            "(" => {
                depth += 1;
                start = false;
            }
            ")" if depth == 0 => return false,
            ")" => depth -= 1,
            "," if depth == 0 => start = true,
            "test" if depth == 0 && start && matches!(rest.get(i + 1), Some(&"," | &")")) => return true,
            _ if depth == 0 => start = false,
            _ => {}
        }
    }
    false
}

/// The code that is built outside of tests as well.
fn without_tests<'a>(tokens: &[&'a str]) -> Vec<&'a str> {
    let (mut kept, mut rest) = (Vec::new(), tokens);
    while let [token, behind @ ..] = rest {
        if is_test_attr(rest) {
            rest = &rest[item(rest)..];
        } else {
            kept.push(*token);
            rest = behind;
        }
    }
    kept
}

/// How many tokens the item at the start of `tokens` has, with its attributes:
/// up to its semicolon, its last brace, or the comma behind a field.
fn item(tokens: &[&str]) -> usize {
    let (mut open, mut generics) = (0usize, 0usize);
    let (mut attribute, mut keyword_item) = (false, false);
    for (at, token) in tokens.iter().enumerate() {
        match *token {
            "#" if open == 0 => attribute = true,
            "(" | "[" | "{" => open += 1,
            ")" | "]" | "}" if open == 0 => return at,
            ")" | "]" | "}" => {
                open -= 1;
                if open == 0 && *token == "}" {
                    return at + 1;
                }
                attribute &= open > 0;
            }
            "fn" | "impl" | "trait" | "mod" | "use" | "const" | "static" | "type" | "extern" | "struct" | "enum" | "union"
                if open == 0 && !attribute =>
            {
                keyword_item = true;
            }
            "<" if open == 0 && !attribute => generics += 1,
            ">" if open == 0 && !attribute => generics = generics.saturating_sub(1),
            ";" if open == 0 && !attribute => return at + 1,
            "," if open == 0 && generics == 0 && !attribute && !keyword_item => return at + 1,
            _ => {}
        }
    }
    tokens.len()
}
