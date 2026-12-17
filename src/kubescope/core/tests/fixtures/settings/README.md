# Settings fixtures

Each case is a pair:

- `NAME.in.json`: a settings file as a person (or an old version of the app)
  might have left it, damaged on purpose in the `damaged` case.
- `NAME.expected.json`: what `kubescope.settings.Settings` of the Python app
  saves after loading that file.

`tests/settings_parity.rs` makes the Rust `Settings` load each input and save it,
and requires the same bytes. To make the pairs again, from the root of the
repository, with the Python environment of the app:

    .venv/bin/python -I src/kubescope/core/tests/fixtures/settings/make_fixtures.py

It goes away with the Python code, once the migration is done; the pairs stay.
