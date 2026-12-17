# Contributing to KubeScope

Thanks for helping. KubeScope is a desktop IDE for Kubernetes
written in Python with PySide6. This page gets you from a clone to a pull request;
the details live in two other files:

- [AGENTS.md](AGENTS.md): architecture, code standards, UI and translations,
  packaging, and the quality bar. It applies to people and AI assistants alike.
- [COMMITING.md](COMMITING.md): the commit message format (Conventional Commits).

## Set up

```bash
git clone https://github.com/dcotecnologia/kubescope.git
cd kubescope
make setup          # uv sync with the dev and build extras, and the pre-commit hook
```

Run the app against a cluster with `make run`, or without any cluster using fake
data with `make preview`. `make dev` runs the app and restarts it every time you
save a source, `.ui` or language file.

### The Rust port

The rewrite in Rust lives in `src/kubescope/core`, the first crate of the Cargo workspace at the root,
and nothing in the app uses it yet. On this branch the app is called Kubescope Next (the command is
`kubescope-next`, and it keeps its files in a `kubescope-next` folder), so it can be
installed beside the Python app without touching its settings. It needs the Rust toolchain
([rustup](https://rustup.rs)); `make setup` does not install it. The Python
`Makefile` of this branch has only Rust targets: `make build`, `make dev`, `make lint`,
`make format`, `make test`, `make coverage`, `make deny`, `make setup` and `make clean`. `docker compose run --rm build` runs `make lint`, `make test` and
`make build` in a clean Ubuntu 22.04, with nothing installed on your computer but
Docker. The Python targets above (`run`,
`dev`, `ui`, `i18n`, the packaging ones) are not in it.

## Extensions

A feature that is not for everyone is an extension, not part of the app. Write it against the
[SDK](https://github.com/dcotecnologia/kubescope-sdk) (see its
[guides](https://github.com/dcotecnologia/kubescope-sdk/tree/main/docs)); the existing ones are
[Gabi](https://github.com/dcotecnologia/kubescope-ai-gabi) and
[AWS](https://github.com/dcotecnologia/kubescope-aws), each with its own repository and
contributing guide. A change to what the app lends to extensions goes in the SDK first, then in
`src/kubescope/extensions/`. An extension imports no Qt class: what it draws, and the Qt services it needs
(timers, icons, translations), are components of `src/kubescope/extensions/components.py`, described in the
Components guide of the SDK; add what is missing there, with its test.

## Workflow

1. Pull the latest `main` and create a branch. Do not commit to `main` directly.
2. Make one focused change per commit, with its tests.
3. Run the checks below.
4. Open a pull request that says what changed and why. Link the issue if there is
   one.

## Checks

```bash
make dev      # run the app, link the extensions of the folders next to this one, restart on every change
make setup    # the Rust components and cargo-nextest, cargo-llvm-cov and cargo-deny
make lint     # rustfmt in check mode, clippy and rustdoc, warnings are errors
make test     # nextest on the tests of the Rust port, then the doc tests (ARGS=name runs one)
make coverage # the tests under llvm-cov, fails under COVERAGE_MIN percent of the lines
make deny     # cargo-deny: advisories, licenses and where the code comes from
make test-serial   # the same in one process, slower: the reference when a test fails only in parallel
make ui       # leaves no diff in src/kubescope/ui
make i18n     # leaves no untranslated texts in src/kubescope/languages
```

CI runs the same pre-commit hooks, the generated-UI check, and the tests on
Python 3.15. A pull request must be green. CI does not build the Rust port yet,
so run `make lint` and `make test` yourself when you touch `src/kubescope/core`.

## Commit messages

Follow [COMMITING.md](COMMITING.md):

```text
feat(pods): show CPU, memory and restarts columns
fix(cluster): ignore Pod metrics when metrics-server is missing
docs: describe the AppImage build in the README
```

English, imperative mood, no trailing period, and no AI assistant as co-author.

## Changelog

Every user-visible change adds a line to the `[Unreleased]` section of
[CHANGELOG.md](CHANGELOG.md), and each line ends with the GitHub user who wrote
the commit, like GitHub's own release notes do:

```text
- The window opens at the size it had when it was closed by @danilogco
```

The release workflow publishes the section of the tag as the release notes.

## Where changes go

| Change | Place |
| ------ | ----- |
| Cluster queries and parsing of the API responses | `src/kubescope/cluster.py` |
| Data shapes, formatters, sort and highlight rules | `kubescope.sdk.models`, in the `kubescope-sdk` project |
| Widgets, pages and interactions | `src/kubescope/window.py` and the `.ui` files |
| Preferences | `src/kubescope/settings.py` |
| Friendly error messages | `src/kubescope/utils/errors.py` |
| Colors, themes and the theme editor | `src/kubescope/theme.py`, `theme_editor.py` |
| The changelog the app shows | edit `CHANGELOG.md`, then run `make changelog` to copy it into the package |
| A theme to share with everyone | `src/kubescope/themes/` (see its README) |

Edit layouts in the `.ui` files and run `make ui`; never edit `ui_*.py` by hand.
Wrap user-visible text in `self.tr(...)` and run `make i18n` to add
the new text to every language file, then translate it there.

## Themes and languages

- **A theme:** build it in Settings > New theme..., copy its JSON file into
  `src/kubescope/themes/` and run `make test`. The folder's README has the
  rules.
- **A language:** `make language CODE=<code> NAME=<name in that language>`, translate
  `src/kubescope/languages/<code>.json`. `make test` fails while any text is
  untranslated.

The steps are in the "Contribute a theme or a language" section of the README.

## Security

Report vulnerabilities privately as described in [SECURITY.md](SECURITY.md), not
in a public issue.

## License

By contributing you agree that your work is released under the [MIT License](LICENSE).
