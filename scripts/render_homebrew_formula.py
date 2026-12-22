#!/usr/bin/env python3
"""Render the Homebrew formula for a delgui release.

.github/workflows/homebrew-tap.yml runs this for each stable release and opens
a pull request on NicolasSchuler/homebrew-tap with the result. Make lasting
changes to the formula here: the next release undoes any made only in the tap.
"""

import argparse
import re
import string
import sys
from pathlib import Path

TARGETS = ("aarch64-apple-darwin", "x86_64-apple-darwin", "x86_64-unknown-linux-gnu")

# Each target's checksum goes where its name stands, with "_" for "-".
FORMULA = string.Template("""\
class Delgui < Formula
  desc "Desktop GUI for delta diffs and click-by-click interactive merging"
  homepage "https://nicolasschuler.github.io/delgui/"
  # Linux x86_64 build; the macOS builds below override it.
  url "https://github.com/NicolasSchuler/delgui/releases/download/v$version/delgui-x86_64-unknown-linux-gnu.tar.xz"
  sha256 "$x86_64_unknown_linux_gnu"
  license "MIT"

  livecheck do
    url :stable
    strategy :github_latest
  end

  depends_on "git"
  depends_on "git-delta"

  on_macos do
    on_arm do
      url "https://github.com/NicolasSchuler/delgui/releases/download/v$version/delgui-aarch64-apple-darwin.tar.xz"
      sha256 "$aarch64_apple_darwin"
    end

    on_intel do
      url "https://github.com/NicolasSchuler/delgui/releases/download/v$version/delgui-x86_64-apple-darwin.tar.xz"
      sha256 "$x86_64_apple_darwin"
    end
  end

  on_linux do
    depends_on arch: :x86_64
  end

  def install
    bin.install "delgui"

    # Homebrew will automatically install these, so we don't need to do that
    doc_files = Dir["README.*", "readme.*", "LICENSE", "LICENSE.*", "CHANGELOG.*"]
    leftover_contents = Dir["*"] - doc_files

    # Install any leftover files in pkgshare; these are probably config or
    # sample files.
    pkgshare.install(*leftover_contents) unless leftover_contents.empty?
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/delgui --version")
  end
end
""")


def render(version: str, checksums: str) -> str:
    """Return the formula for `version`, given the text of its sha256.sum."""
    if not re.fullmatch(r"(0|[1-9][0-9]*)(\.(0|[1-9][0-9]*)){2}", version):
        raise ValueError(f"version must be X.Y.Z, not {version!r}")
    # sha256.sum lines read "<sha256> *<file>".
    digests = {
        file: digest
        for digest, file in re.findall(r"^([0-9a-f]{64}) [ *](\S+)$", checksums, re.MULTILINE)
    }
    values = {"version": version}
    for target in TARGETS:
        archive = f"delgui-{target}.tar.xz"
        if archive not in digests:
            raise ValueError(f"no checksum for {archive}")
        values[target.replace("-", "_")] = digests[archive]
    return FORMULA.substitute(values)


def main() -> None:
    parser = argparse.ArgumentParser(description="Render the Homebrew formula for a delgui release.")
    parser.add_argument("--version", required=True, help="the release's version, X.Y.Z")
    parser.add_argument("--checksums", required=True, type=Path, help="the release's sha256.sum")
    parser.add_argument("--output", required=True, type=Path, help="the formula file to write")
    args = parser.parse_args()
    try:
        formula = render(args.version, args.checksums.read_text(encoding="utf-8"))
    except (OSError, ValueError) as error:
        sys.exit(f"error: {error}")
    args.output.write_text(formula, encoding="utf-8")


if __name__ == "__main__":
    main()
