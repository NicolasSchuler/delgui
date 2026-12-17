<div align="center">

# <img src="docs/images/delgui-icon.png" width="48" height="48" align="absmiddle" alt=""> delgui

**Paste two versions. Pick what to keep.**

A desktop diff and merge tool for macOS and Linux, powered by Git and
[delta](https://github.com/dandavison/delta).

[Install](docs/install.md) · [Try it](#try-it) · [Online manual](https://nicolasschuler.github.io/delgui/) · [Git setup](docs/git.md)

</div>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/delgui.png">
  <img src="docs/images/delgui-light.png" alt="Two versions of a Rust file in editable panels. The side-by-side diff highlights a new greeting, a timeout and a validation check.">
</picture>

<p align="center"><em>With <a href="docs/combining.md">Combine…</a>, you can take the new <code>cfg.validate()</code> check and keep the original greeting.</em></p>

<a name="install"></a>
<a name="quickstart"></a>

## Try it

Install with Homebrew (`brew install NicolasSchuler/tap/delgui`, which also installs `git-delta` and `git`),
or [download delgui](docs/install.md#download-a-prebuilt-binary) with
[delta](https://github.com/dandavison/delta#installation) 0.18 or newer and Git 2.42 or newer
on your `PATH`. You can compare text outside a Git repository.

1. Run `delgui` from a terminal. Paste the original into **A** and the revision into **B**.
2. Click **Compare** or press <kbd>⌘Enter</kbd> on macOS or <kbd>Ctrl+Enter</kbd> on Linux.
3. Use **Copy diff** to share the changes or **Combine…** to build a new version.

[Try a guided example →](docs/guide.md) · [All guides for this version](docs/README.md)

## Working with files

- `delgui old.rs new.rs` [compares two files](docs/comparing.md).
- `delgui --paste new.rs` [compares your clipboard with a file](docs/clipboard.md).
- `delgui --watch a.rs b.rs` [follows changes saved to disk](docs/watching.md).

You can also [review a Git diff](docs/git.md#review-changes-with-git-difftool)
or [resolve a merge conflict](docs/git.md#resolve-conflicts-with-git-mergetool).

## What happens to my text?

Git finds the changes and delta highlights them. delgui passes the comparison through
local pipes. Your panel text stays out of the preferences file.
[See what gets saved](docs/privacy.md).

---

<div align="center">

[Get help](docs/troubleshooting.md) · [Reference](docs/reference.md) · [Changelog](CHANGELOG.md) · [Contribute](https://github.com/NicolasSchuler/delgui/blob/main/CONTRIBUTING.md) · [LLM guide](llms.txt)

delgui is an independent [MIT-licensed](LICENSE) project. Thanks to everyone who builds and
maintains [delta](https://github.com/dandavison/delta).

</div>
