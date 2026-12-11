<div align="center">

# delgui

**Paste two versions. See the real delta diff. Merge them a click at a time.**

[![CI](https://github.com/NicolasSchuler/delgui/actions/workflows/ci.yml/badge.svg)](https://github.com/NicolasSchuler/delgui/actions/workflows/ci.yml)
[![Latest release](https://img.shields.io/github/v/release/NicolasSchuler/delgui)](https://github.com/NicolasSchuler/delgui/releases/latest)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
![macOS and Linux](https://img.shields.io/badge/platform-macOS%20%7C%20Linux-lightgrey.svg)
[![requires delta ≥ 0.18](https://img.shields.io/badge/requires-delta%20%E2%89%A5%200.18-green.svg)](https://github.com/dandavison/delta)

</div>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/delgui.png">
  <source media="(prefers-color-scheme: light)" srcset="docs/images/delgui-light.png">
  <img alt="delgui comparing two versions of a Rust file side by side, with syntax highlighting and the changed characters picked out" src="docs/images/delgui.png">
</picture>

delgui is a desktop diff and merge app for macOS and Linux in which every line is drawn by
[delta](https://github.com/dandavison/delta), the syntax-highlighting diff pager for git.

## Why delgui

- **Paste, don't save.** Compare text from anywhere, without temp files or an online diff tool
  you can't trust with private code.
- **It *is* delta.** Syntax highlighting, side by side, line numbers and your gitconfig, drawn by
  the delta binary itself rather than an imitation.
- **Catches the small stuff.** Changed characters are picked out by default, so a `<` that became
  `<=` stands out.
- **Merge without conflict markers.** Build one file from several versions, one difference at a
  time. It works as `git mergetool` too.
- **Fits your git workflow.** Use it as `git difftool`, or have it follow files on disk and
  compare again on every save.

## Install

You need [delta](https://github.com/dandavison/delta#installation) 0.18 or newer and Git
with named pipe support (2.42 or newer) on your `PATH` (`brew install git-delta git`). Then:

```sh
curl --proto '=https' --tlsv1.2 -LsSf https://github.com/NicolasSchuler/delgui/releases/latest/download/delgui-installer.sh | sh
```

Prebuilt binaries (macOS, Linux x86-64) and building from source are covered in
[Install](docs/install.md). On macOS, start delgui from a terminal so it finds Homebrew's delta
([why](docs/install.md#start-delgui-from-a-terminal-on-macos)).

## Quickstart

```sh
delgui                  # paste into panels A and B, then press ⌘Enter
delgui old.rs new.rs    # compare two files
git difftool            # after the one-time setup below
```

After the first <kbd>⌘Enter</kbd> the diff follows your typing. Press <kbd>⌘/</kbd> to see every
shortcut; on Linux, use Ctrl where macOS uses ⌘. To make delgui your `git difftool` and
`git mergetool`, run the one-time setup in [Use with git](docs/git.md).

## Build one file from two versions

Click **Combine…** and delgui adds a result panel to build. Every difference gets a
**Use B's version** button, so you assemble the file you want a click at a time and then save it.
The [guide](docs/guide.md#building-a-result) shows how.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/merge.png">
  <source media="(prefers-color-scheme: light)" srcset="docs/images/merge-light.png">
  <img alt="Building a result with B's first difference already taken: each of the three left has a Use B's version button, the strip offers Undo, and the result being assembled sits along the bottom" src="docs/images/merge.png">
</picture>

## Documentation

- [Guide](docs/guide.md): a five-minute tour, then everything the app does
- [Install](docs/install.md): the installer, prebuilt binaries, building from source, and delta itself
- [Use with git](docs/git.md): set delgui up as git's difftool and mergetool
- [Troubleshooting](docs/troubleshooting.md): error messages, fixes and frequently asked questions
- [Reference](docs/reference.md): every setting, shortcut, flag and limit, generated from the source
- [Changelog](CHANGELOG.md) · [Contributing](CONTRIBUTING.md)

## License

MIT, see [LICENSE](LICENSE). delta is a separate project under its own licence. delgui runs
whichever copy is on your `PATH` and does not bundle it.
