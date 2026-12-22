//! Interpret options before touching the clipboard, probing dependencies or opening a window.

use std::ffi::OsString;
use std::path::PathBuf;

#[derive(Clone, Copy)]
enum Flag {
    Paste,
    Combine,
    Watch,
    Hotkey,
    MergeTool,
    EndOfOptions,
    Version,
    Help,
}

// Keep aliases in the same table as the flags they name. Both the parser and
// the documentation checks must see every spelling.
const FLAGS: &[(&str, Flag)] = &[
    ("--paste", Flag::Paste),
    ("--combine", Flag::Combine),
    ("--watch", Flag::Watch),
    ("--hotkey", Flag::Hotkey),
    ("--mergetool", Flag::MergeTool),
    ("--", Flag::EndOfOptions),
    ("--version", Flag::Version),
    ("--help", Flag::Help),
    ("-h", Flag::Help),
];

/// Every spelling accepted by the parser, in reference order.
#[cfg(test)]
pub(super) fn flags() -> impl Iterator<Item = &'static str> {
    FLAGS.iter().map(|&(name, _)| name)
}

/// Help and version must work even when the dependencies for a window are missing.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Command {
    Help,
    Version,
    Open { inputs: Inputs, watch: bool, hotkey: bool },
}

/// Only a Git merge reserves three input slots and has a separate write target.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Inputs {
    Panels { files: Vec<PathBuf>, paste: bool, combine: bool },
    Merge { files: [PathBuf; 3], merged: PathBuf },
}

/// Parse arguments after the program name, keeping paths in their native encoding.
///
/// # Errors
///
/// Returns a usage error for unknown options or an invalid merge invocation.
pub(super) fn parse(mut args: impl Iterator<Item = OsString>) -> Result<Command, String> {
    let mut files = Vec::new();
    let (mut paste, mut combine, mut watch, mut hotkey) = (false, false, false, false);
    while let Some(arg) = args.next() {
        let flag = FLAGS.iter().find_map(|&(name, flag)| (arg == name).then_some(flag));
        match flag {
            Some(Flag::Help) => return Ok(Command::Help),
            Some(Flag::Version) => return Ok(Command::Version),
            Some(Flag::Paste) => paste = true,
            Some(Flag::Combine) => combine = true,
            Some(Flag::Watch) => watch = true,
            Some(Flag::Hotkey) => hotkey = true,
            Some(Flag::EndOfOptions) => {
                files.extend(args.map(PathBuf::from));
                break;
            }
            Some(Flag::MergeTool) => {
                if paste || combine || !files.is_empty() {
                    return Err("--mergetool cannot follow --paste, --combine or other files".into());
                }
                // Git can pass a literal "--version" as MERGED. Treating it as
                // an option would exit successfully and stage an unresolved file.
                let [base, local, remote, merged]: [PathBuf; 4] = args
                    .map(PathBuf::from)
                    .collect::<Vec<_>>()
                    .try_into()
                    .map_err(|_| "--mergetool needs exactly four files — BASE LOCAL REMOTE MERGED, \
                                   which is what git passes.")?;
                let inputs = Inputs::Merge { files: [base, local, remote], merged };
                return Ok(Command::Open { inputs, watch, hotkey });
            }
            None if arg.as_encoded_bytes().starts_with(b"-") => {
                return Err(format!("unknown option {}", arg.to_string_lossy()));
            }
            None => files.push(PathBuf::from(arg)),
        }
    }
    let inputs = Inputs::Panels { files, paste, combine };
    Ok(Command::Open { inputs, watch, hotkey })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn command(args: &[&str]) -> Result<Command, String> {
        parse(args.iter().map(OsString::from))
    }

    #[test]
    fn every_flag_is_a_literal_path_in_every_git_position() {
        for flag in flags().chain(["-", "--unknown"]) {
            for position in 0..4 {
                let mut args = ["--mergetool", "base", "ours", "theirs", "out"];
                args[position + 1] = flag;
                let [_, base, local, remote, merged] = args.map(PathBuf::from);
                let inputs = Inputs::Merge { files: [base, local, remote], merged };
                assert_eq!(
                    command(&args),
                    Ok(Command::Open { inputs, watch: false, hotkey: false }),
                    "{args:?}"
                );
            }
        }
    }

    #[test]
    fn a_separator_ends_option_parsing_even_between_files() {
        let inputs = Inputs::Panels {
            files: ["old", "--paste", "--mergetool", "-h", "--"].map(PathBuf::from).into(),
            paste: false,
            combine: true,
        };
        assert_eq!(
            command(&["--combine", "old", "--watch", "--hotkey", "--", "--paste", "--mergetool", "-h", "--"]),
            Ok(Command::Open { inputs, watch: true, hotkey: true })
        );
        assert!(command(&["--wach"]).is_err());
    }

    #[test]
    fn git_inputs_cannot_share_slots_with_ordinary_inputs() {
        for prefix in ["earlier", "--paste", "--combine"] {
            assert!(command(&[prefix, "--mergetool", "base", "local", "remote", "out"]).is_err());
        }
    }

    #[cfg(unix)]
    #[test]
    fn paths_need_not_be_utf8() {
        use std::os::unix::ffi::OsStringExt as _;

        let name = OsString::from_vec(b"file-\xff".to_vec());
        let path = PathBuf::from(&name);
        let ordinary = parse([name.clone(), "--".into(), name.clone()].into_iter()).unwrap();
        let Command::Open { inputs: Inputs::Panels { files, .. }, .. } = ordinary else {
            panic!("expected input files");
        };
        assert_eq!(files, [path.clone(), path.clone()]);
        let args = ["--mergetool".into(), name.clone(), "ours".into(), "theirs".into(), name];
        let Command::Open { inputs: Inputs::Merge { files, merged }, .. } = parse(args.into_iter()).unwrap() else {
            panic!("expected a Git merge");
        };
        assert_eq!(files[0], path);
        assert_eq!(merged, path);
    }
}
