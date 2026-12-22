[← Documentation](README.md) · [First comparison](guide.md)

# Install delgui

Install with [Homebrew](#install-with-homebrew-or-the-installer-script), which also installs
delta and Git. Or use the [shell installer](#install-with-homebrew-or-the-installer-script),
[download a prebuilt archive](#download-a-prebuilt-binary) or [build from source](#build-from-source).
Then [check your installation](#check-that-it-works).

## Requirements

You need macOS or Linux, **delta 0.18 or newer** and **Git 2.42 or newer** with
[named pipe support](https://github.com/git/git/blob/master/Documentation/RelNotes/2.42.0.adoc).
delgui uses the ones on your `PATH`. Check what your terminal finds.

```sh
delta --version
git --version
```

Git compares the text even outside a repository. delgui checks that Git can
read two test buffers at startup. Some distributions backport the necessary Git fix.
On macOS, delgui uses a Git from Homebrew or MacPorts if Apple’s own is too old.
delgui uses Unix pipes and process groups, so there is no Windows build.

### Install delta

Homebrew users can skip this step: `brew install NicolasSchuler/tap/delgui` installs delta
and Git as well. For any other install method, run `brew install git-delta git` or use one of
the options below. The formula `git-delta` supplies the `delta` command.

You can also install delta with `cargo install git-delta` or use
[delta’s prebuilt binaries](https://github.com/dandavison/delta/releases).
On Linux, use your distribution’s packages if they meet the version requirements.
If you use X11 on Debian or Ubuntu, install `libxkbcommon-x11-0` as well.

## Install with Homebrew or the installer script

With Homebrew on macOS or Linux, one command installs delgui, delta and Git.

```sh
brew install NicolasSchuler/tap/delgui
```

Without Homebrew, [install delta](#install-delta) and Git yourself. The shell installer then
puts the latest delgui in `~/.cargo/bin`, or in `$CARGO_HOME/bin` if you set that variable.

```sh
curl --proto '=https' --tlsv1.2 -LsSf https://github.com/NicolasSchuler/delgui/releases/latest/download/delgui-installer.sh | sh
```

Both install the prebuilt binaries described below. On Linux, check
[which systems they run on](#linux-with-glibc) first.

## Download a prebuilt binary

Run `uname -sm` to find your platform. Pick **one** of the blocks below and run it
in an empty directory. It installs the executable in `~/.local/bin`, replacing any
existing delgui there. If you use the download link instead, start with the `tar` command
in your downloads directory.

[Apple silicon](#mac-with-apple-silicon) · [Intel Mac](#intel-mac) · [Linux x86-64](#linux-with-glibc)

> The binaries are unsigned and the Mac builds are not notarised. The
> [release page](https://github.com/NicolasSchuler/delgui/releases/latest) has SHA-256
> checksums and GitHub build provenance attestations for the archives.
> If macOS blocks a download, you can [build from source](#build-from-source).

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

The binary is built on Ubuntu 24.04 (glibc 2.39). `ldd --version` shows your version.
On an older distribution, on Alpine or on Linux arm64, [build from source](#build-from-source).

For `Linux x86_64`, [download the archive](https://github.com/NicolasSchuler/delgui/releases/latest/download/delgui-x86_64-unknown-linux-gnu.tar.xz)
or run these commands.

```sh
curl -fLO https://github.com/NicolasSchuler/delgui/releases/latest/download/delgui-x86_64-unknown-linux-gnu.tar.xz
tar xf delgui-x86_64-unknown-linux-gnu.tar.xz
mkdir -p "$HOME/.local/bin"
install -m 755 delgui-x86_64-unknown-linux-gnu/delgui "$HOME/.local/bin/delgui"
```

## Check that it works

Open a new terminal and run these commands.

```sh
delgui --version
delgui
```

If the window opens with two panels, [paste the sample settings](guide.md).
`delgui --version` works even without Git or delta, so opening the window checks more
than the version command. [Check a startup error](troubleshooting.md).

If the shell reports `command not found`, add the folder for your install method to `PATH`.

| Installed with | Folder |
| --- | --- |
| Homebrew | No change needed |
| The shell installer or Cargo | `~/.cargo/bin` |
| The archive commands above | `~/.local/bin` |

For example, add this line to your shell’s startup file, such as `~/.zshrc` on macOS. Then
open another terminal.

```sh
export PATH="$HOME/.local/bin:$PATH"
```

## Upgrading from 0.2.0

Install the new version over the old one, then run the [Git setup](git.md#set-up) again,
because the recipe now passes `--`, which 0.2.0 rejects. If Git shows `unknown option --`,
the old copy still runs. `command -v delgui` shows where it is.

If you stay on 0.2.0, use [its own reference](https://github.com/NicolasSchuler/delgui/blob/v0.2.0/docs/reference.md)
and note two problems that can cost you work.

- On macOS, quitting from the Dock or logging out during `git mergetool` can report an
  unsaved merge as resolved.
- On any system, closing a minimised or covered window can skip the unsaved-text prompt.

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

## Start delgui from a terminal on macOS

Homebrew and the downloads install a command. Start it from a terminal, or let Git start it.

For Finder, the Dock and Spotlight, build an app on your own Mac. You need a checkout of the
source, Rust as [described above](#build-from-source) and [just](https://just.systems/).

```sh
just app
```

This puts `delgui.app` in the `target` folder. Move it to your Applications folder. There is no
app to download, because macOS blocks one that isn’t signed with an Apple Developer account.

Anything started from Finder, the Dock or another launcher gets a shorter `PATH` than your
terminal has. delgui then also looks for delta and Git where Homebrew, MacPorts and Cargo
install them, and in `~/.local/bin`. If yours are somewhere else, point the launcher at a script
that sets `PATH` first.

```sh
#!/bin/sh
export PATH="/folder/with/delta:/folder/with/delgui:$PATH"
exec delgui "$@"
```

## Uninstall

For Homebrew, run `brew uninstall delgui`. For an archive, remove the executable you
installed, usually `~/.local/bin/delgui`. For the shell installer, remove
`~/.cargo/bin/delgui`. For an installation made by Cargo, run `cargo uninstall delgui`.
If you built the app for Finder, delete `delgui.app` too.
Git and delta remain available for other programs.

To forget preferences and window size too, quit delgui and remove its
[settings files](reference.md#settings-file-and-privacy).

---

[Try a comparison](guide.md) · [Set up Git](git.md) · [Troubleshooting](troubleshooting.md)
