# delgui documentation

delgui is a desktop GUI for [delta](https://github.com/dandavison/delta): paste or open two
versions, see delta's real diff, and build one file from several. The [README](../README.md) is
the short introduction; everything else is here.

## Start here

- [Install](install.md): the installer script, prebuilt binaries, building from source, and
  installing delta itself
- [A five-minute tour](guide.md#a-five-minute-tour): compare the example pair, step through the
  differences, then paste your own text

## Use delgui

- [Guide](guide.md): the whole app, task by task
  - [Panels and the baseline](guide.md#panels-and-the-baseline)
  - [Reading the diff](guide.md#reading-the-diff)
  - [Ignoring noise](guide.md#ignoring-noise)
  - [Building a result](guide.md#building-a-result)
  - [Capturing from other apps](guide.md#capturing-from-other-apps)
  - [Matching your terminal](guide.md#matching-your-terminal)
  - [What delgui writes to disk](guide.md#what-delgui-writes-to-disk)
- [Use with git](git.md): difftool and mergetool, set up once
- [Troubleshooting](troubleshooting.md): the error messages, what they mean, and frequently asked
  questions

## Look things up

- [Reference](reference.md): every setting, shortcut, flag and limit. It is generated from the
  source, so it cannot drift from the app.
- [Changelog](../CHANGELOG.md): what changed in each release

## Contribute and maintain

- [Contributing](../CONTRIBUTING.md): building, testing and the house rules
- [Architecture plan](architecture-plan.md): the review findings, implementation and checks
- [Test coverage and performance plan](coverage-and-performance-plan.md): regression checks and measured speedups
- [Design research](research.md): the measurements behind every decision that looks arbitrary
- [GUI scenarios](qa/README.md): the end-to-end scenarios run against the app before a release
- [Releasing](../RELEASING.md): how a release is cut
- [Example inputs](../examples/README.md): small files to try the app with
