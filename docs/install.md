# Install delgui

This page covers getting delgui and delta onto a Mac or a Linux machine, checking that both work,
and removing delgui again. delgui is a window around delta, so you need both.

## Requirements

- **delta** 0.18 or newer, on your `PATH`. delgui draws no diff itself: every line comes from
  delta.
- **Git** with [named pipe support](https://github.com/git/git/blob/master/Documentation/RelNotes/2.42.0.adoc)
  on your `PATH`. Use Git 2.42 or newer. delgui checks that Git reads both test buffers
  at startup, so a distribution with the fix backported can work too.
- **macOS** (Apple Silicon or Intel) or **Linux**. The prebuilt Linux binary is for x86-64.

There is no Windows build: the way delgui passes your text to delta without temporary files exists
only on Unix-like systems, so it does not compile on Windows.

## Install with the installer script

Every release from 0.3.0 on ships an installer script. It downloads the binary for your machine
and puts it in `~/.cargo/bin` (or `$CARGO_HOME/bin` if you set `CARGO_HOME`). There is no
Homebrew formula for delgui yet; `brew install git-delta` installs delta only.

```sh
curl --proto '=https' --tlsv1.2 -LsSf https://github.com/NicolasSchuler/delgui/releases/latest/download/delgui-installer.sh | sh
```

If that folder is not on your `PATH` yet, the script adds it to your shell's startup files; open a
new terminal afterwards. The script does not install delta: see [Install delta](#install-delta).

## Download a prebuilt binary

Every release has an archive for each supported platform. Not sure which Mac you have? `uname -m`
prints `arm64` on Apple Silicon and `x86_64` on Intel.

On a Mac with Apple Silicon:

```sh
curl -fLO https://github.com/NicolasSchuler/delgui/releases/latest/download/delgui-aarch64-apple-darwin.tar.xz
tar xf delgui-aarch64-apple-darwin.tar.xz
mkdir -p ~/.local/bin
install -m 755 delgui-aarch64-apple-darwin/delgui ~/.local/bin/delgui
```

On an Intel Mac:

```sh
curl -fLO https://github.com/NicolasSchuler/delgui/releases/latest/download/delgui-x86_64-apple-darwin.tar.xz
tar xf delgui-x86_64-apple-darwin.tar.xz
mkdir -p ~/.local/bin
install -m 755 delgui-x86_64-apple-darwin/delgui ~/.local/bin/delgui
```

On Linux (x86-64):

```sh
curl -fLO https://github.com/NicolasSchuler/delgui/releases/latest/download/delgui-x86_64-unknown-linux-gnu.tar.xz
tar xf delgui-x86_64-unknown-linux-gnu.tar.xz
mkdir -p ~/.local/bin
install -m 755 delgui-x86_64-unknown-linux-gnu/delgui ~/.local/bin/delgui
```

The archives do not include delta. `~/.local/bin` is often on `PATH` already on Linux, and usually
is not on macOS: if `delgui --version` answers "command not found", add
`export PATH="$HOME/.local/bin:$PATH"` to your shell's startup file (`~/.zshrc` with the default
macOS shell) and open a new terminal.

> [!NOTE]
> The binaries are not signed or notarised. macOS checks that only for files a browser or another
> app has marked as downloaded ("quarantined"), and `curl` does not add that mark, so the commands
> above work as shown. If you downloaded an archive with a browser and macOS refuses to open
> delgui, remove the mark with `xattr -d com.apple.quarantine ~/.local/bin/delgui`.

## Build from source

You need Rust 1.95 or newer (`rustup update` brings an older toolchain up to date). On Linux the
build also needs the GTK 3, xkbcommon and Wayland development packages; on Debian or Ubuntu,
`sudo apt-get install libgtk-3-dev libxkbcommon-dev libwayland-dev libxkbcommon-x11-0`.
The last package is needed at runtime on X11. Then either:

```sh
# let Cargo fetch the source
cargo install --locked --git https://github.com/NicolasSchuler/delgui delgui

# or clone the repository and install from the checkout
git clone https://github.com/NicolasSchuler/delgui.git
cd delgui
cargo install --locked --path crates/delgui
```

Both put `delgui` in `~/.cargo/bin`. `cargo build --release` in a checkout leaves it at
`target/release/delgui` instead.

## Install delta

delgui runs whichever delta comes first on your `PATH`, and needs 0.18 or newer. Any of these works:

- With Homebrew, on macOS or Linux: `brew install git-delta`
- With Rust: `cargo install git-delta`
- A prebuilt binary from [delta's releases page](https://github.com/dandavison/delta/releases)

Distribution packages often lag behind; if yours is older than 0.18, use one of the above instead.
delgui never changes delta's configuration, and the `[delta]` section of your gitconfig applies to
it: see [Matching your terminal](guide.md#matching-your-terminal).

### Check that it works

Run `delgui --version`, which answers even before delta is installed, and `delta --version`, which
should say 0.18 or newer. Then compare the example pair from a checkout with
`delgui examples/config_before.rs examples/config_after.rs`, or run `delgui`, paste two versions
of any text into its two panels and press <kbd>⌘Enter</kbd>. If delgui stops with a message instead of opening a window,
[Troubleshooting](troubleshooting.md) explains each one.

**Next:** take the [five-minute tour](guide.md#a-five-minute-tour), or
[set delgui up as Git's difftool](git.md).

## Start delgui from a terminal on macOS

delgui finds delta and Git only through your `PATH`: there is no setting for their location and no
bundled copy. Your terminal's `PATH` usually includes Homebrew's `/opt/homebrew/bin`, but a program
started from Finder, the Dock or another launcher gets the shorter `PATH` that macOS gives every
app. Started that way, delgui reports in a dialog titled "delgui can’t start" that delta was not
found, even though it is installed. This is also why there is no `.app` bundle.

So start delgui from a terminal; `git difftool` and `git mergetool` run from one pass your `PATH`
on. To use a launcher, point it at a small script that sets `PATH` first:

```sh
#!/bin/sh
export PATH="/opt/homebrew/bin:/usr/local/bin:$HOME/.cargo/bin:$HOME/.local/bin:$PATH"
exec delgui "$@"
```

## Uninstall

Delete the binary: `~/.cargo/bin/delgui` if it came from the installer script or `cargo install`
(`cargo uninstall delgui` also works for the latter), or `~/.local/bin/delgui` (or wherever you
copied it) for a prebuilt binary. If the installer script added `~/.cargo/bin` to your `PATH` and
nothing else uses that folder, you can remove the line it added to your shell's startup files, such
as `~/.profile` or `~/.zshrc`.

To forget your preferences and window size as well, delete delgui's folder:
`~/Library/Application Support/delgui` on macOS, or `~/.local/share/delgui` on Linux
(`$XDG_DATA_HOME/delgui` if you set `XDG_DATA_HOME`). It never holds panel text;
[the reference](reference.md#settings-file-and-privacy) lists what it does hold. delta is a separate
program, so remove it the way you installed it if you no longer want it.
