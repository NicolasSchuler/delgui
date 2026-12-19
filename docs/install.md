[← Documentation](README.md) · [First comparison](guide.md)

# Install delgui

Install with [Homebrew](#install-with-homebrew-or-the-installer-script) (which also installs
delta and Git), use the [shell installer](#install-with-homebrew-or-the-installer-script),
[download a prebuilt archive](#download-a-prebuilt-binary), or [build from source](#build-from-source).
Then [check your installation](#check-that-it-works).

## Requirements

You need macOS or Linux, **delta 0.18 or newer** and **Git 2.42 or newer** with
[named pipe support](https://github.com/git/git/blob/master/Documentation/RelNotes/2.42.0.adoc).
delgui looks for both programs on your `PATH`. Check what your terminal finds.

```sh
delta --version
git --version
```

Git compares the text even outside a repository. delgui checks that Git can
read two test buffers at startup. Some distributions backport the necessary Git fix.
delgui uses Unix pipes and process groups, so there is no Windows build.

### Install delta

With Homebrew, `brew install git-delta git` installs both dependencies.
The formula `git-delta` supplies the `delta` command. Install delgui separately below.

You can also install delta with `cargo install git-delta` or use
[delta’s prebuilt binaries](https://github.com/dandavison/delta/releases).
On Linux, use your distribution’s packages if they meet the version requirements.
If you use X11 on Debian or Ubuntu, install `libxkbcommon-x11-0` as well.

## Download a prebuilt binary

Run `uname -sm` to find your platform. Pick **one** of the blocks below and run it
in an empty directory. It installs the executable in `~/.local/bin`, replacing any
existing delgui there. If you use the download link instead, start with the `tar` command
in your downloads directory.

[Apple silicon](#mac-with-apple-silicon) · [Intel Mac](#intel-mac) · [Linux x86-64](#linux-with-glibc)

> The binaries are unsigned and the Mac builds are not notarised. The
> [release page](https://github.com/NicolasSchuler/delgui/releases/latest) lists SHA-256
> checksums for the archives, and 0.3.1 and later publish GitHub build provenance
> attestations. If macOS blocks a download, you can [build from source](#build-from-source).

### Mac with Apple silicon

For `Darwin arm64`, [download the archive](https://github.com/NicolasSchuler/delgui/releases/latest/download/delgui-aarch64-apple-darwin.tar.xz)
or run these commands.

```sh
curl -fLO https://github.com/NicolasSchuler/delgui/releases/latest/download/delgui-aarch64-apple-darwin.tar.xz
tar xf delgui-aarch64-apple-darwin.tar.xz
mkdir -p "$HOME/.local/bin"
install -m 755 delgui-aarch64-apple-darwin/delgui "$HOME/.local/bin/delgui"
```

### Intel Mac

For `Darwin x86_64`, [download the archive](https://github.com/NicolasSchuler/delgui/releases/latest/download/delgui-x86_64-apple-darwin.tar.xz)
or run these commands.

```sh
curl -fLO https://github.com/NicolasSchuler/delgui/releases/latest/download/delgui-x86_64-apple-darwin.tar.xz
tar xf delgui-x86_64-apple-darwin.tar.xz
mkdir -p "$HOME/.local/bin"
install -m 755 delgui-x86_64-apple-darwin/delgui "$HOME/.local/bin/delgui"
```

### Linux with glibc

For `Linux x86_64`, [download the archive](https://github.com/NicolasSchuler/delgui/releases/latest/download/delgui-x86_64-unknown-linux-gnu.tar.xz)
or run these commands.

```sh
curl -fLO https://github.com/NicolasSchuler/delgui/releases/latest/download/delgui-x86_64-unknown-linux-gnu.tar.xz
tar xf delgui-x86_64-unknown-linux-gnu.tar.xz
mkdir -p "$HOME/.local/bin"
install -m 755 delgui-x86_64-unknown-linux-gnu/delgui "$HOME/.local/bin/delgui"
```

## Check that it works

In the same terminal, add the install directory to your path and launch the app.

```sh
export PATH="$HOME/.local/bin:$PATH"
delgui --version
delgui
```

If the window opens with two panels, [paste the sample settings](guide.md).
`delgui --version` works even without Git or delta, so opening the window checks more
than the version command.

To make `delgui` available in future terminals, add the `export` line to your shell’s
startup file, such as `~/.zshrc` on macOS, if the directory isn’t already on your `PATH`.
[Check a startup error](troubleshooting.md).

## Which instructions match my version?

The [first comparison](guide.md) works on **0.3.x** and **0.2.0**. Screenshots and the
[generated reference](reference.md) match **0.3.1**.

| Task | 0.2.0 | 0.3.x |
| --- | --- | --- |
| [Configure Git](git.md#set-up) | Use the [tagged recipe](https://github.com/NicolasSchuler/delgui/blob/v0.2.0/docs/reference.md#as-gits-diff-and-merge-tool) | Accepts `--` before file paths |
| [Copy a diff](comparing.md#copying-the-diff) | Copies the displayed layout | Copies a unified patch with panel names |
| [Find unchanged text](comparing.md#finding-text) | Set **Show** to **Whole file** first | **Search whole file** is available after a miss |
| [Preserve the working file](git.md#before-you-quit-unresolved) | Copy the file separately before quitting unresolved | **Save disk copy…** can keep an earlier save or an external edit |

**On macOS with 0.2.0**, keep the window visible while you save and close it.
[Read the merge warning](git.md#resolve-conflicts-with-git-mergetool) before using Git’s
mergetool. For command syntax, use `delgui --help` from your installed copy.

## Build from source

You need Rust 1.95 or newer. On Debian or Ubuntu, install the GUI development packages first.

```sh
sudo apt-get install libgtk-3-dev libxkbcommon-dev libwayland-dev libxkbcommon-x11-0
```

Install the development version directly from the repository with Cargo.

```sh
cargo install --locked --git https://github.com/NicolasSchuler/delgui delgui
```

If you already have a checkout, run `cargo install --locked --path crates/delgui`
from its root instead. Cargo installs into `~/.cargo/bin` by default.
`cargo build --locked --release` leaves the binary in `target/release/delgui`.

If you also installed an archive, `command -v delgui` shows which copy you’re running.
Use `delgui --help` to check [the Git setup for that build](git.md#set-up).

## Install with Homebrew or the installer script

With Homebrew (macOS or Linux), install delgui together with its `git-delta` and `git`
runtime dependencies:

```sh
brew install NicolasSchuler/tap/delgui
```

Or install the latest prebuilt binary into `$CARGO_HOME/bin` (`~/.cargo/bin` by default)
with the shell installer (requires `delta` and `git` on `PATH`):

```sh
curl --proto '=https' --tlsv1.2 -LsSf https://github.com/NicolasSchuler/delgui/releases/latest/download/delgui-installer.sh | sh
```

(The older [0.2.0 release](https://github.com/NicolasSchuler/delgui/releases/tag/v0.2.0) shipped
archives only.)

## Start delgui from a terminal on macOS

Finder, the Dock and other launchers can have a shorter `PATH` than your terminal. If a
launcher reports that delta is missing, run `delgui` from the terminal where
`delta --version` works. A Git command started there inherits the same environment.

There’s no `.app` bundle. If you use a launcher, point it at a script that sets `PATH` first.

```sh
#!/bin/sh
export PATH="/opt/homebrew/bin:/usr/local/bin:$HOME/.cargo/bin:$HOME/.local/bin:$PATH"
exec delgui "$@"
```

## Uninstall

For Homebrew, run `brew uninstall delgui`. For an archive, remove the executable you
installed, usually `~/.local/bin/delgui`. For an installation made by Cargo, run
`cargo uninstall delgui`. Git and delta remain available for other programs.

To forget preferences and window size too, quit delgui and remove its
[settings files](reference.md#settings-file-and-privacy).

---

[Try a comparison](guide.md) · [Set up Git](git.md) · [Troubleshooting](troubleshooting.md)
