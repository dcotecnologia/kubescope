.DEFAULT_GOAL := help

UV ?= uv
CARGO ?= cargo
# the Rust port: a Cargo workspace next to the Python app
RUST_MANIFEST := rust/Cargo.toml

.PHONY: help setup run changelog dev debug preview language screenshot store-screenshots designer ui i18n appimage deb rpm arch snap docker-build windows-remote lint format test test-serial qt-libs build clean rust-build rust-lint rust-format rust-test rust-clean

help: ## List the available commands
	@awk 'BEGIN { FS = ":.*##" } /^[a-zA-Z0-9_-]+:.*##/ { printf "  %-12s %s\n", $$1, $$2 }' $(MAKEFILE_LIST)

setup: ## Sync the project dependencies and install the pre-commit hook
	$(UV) sync --extra dev --extra build
	$(UV) run --extra dev pre-commit install

ifeq ($(shell uname -s),Linux)
QT_XCB_LIB_DIR := $(CURDIR)/vendor/linux/$(shell uname -m)
RUN_ENV := LD_LIBRARY_PATH="$(QT_XCB_LIB_DIR):$${LD_LIBRARY_PATH}"
else
RUN_ENV :=
endif

run: qt-libs $(UI_PY) ## Start the desktop app
	$(RUN_ENV) $(UV) run kubescope

dev: qt-libs $(UI_PY) ## Start the app with the SDK and the extensions of the folders next to it, and restart it whenever the source changes
	$(UV) sync --frozen --extra dev --extra build
	@if [ -d ../kubescope-sdk ]; then $(UV) pip install -q -e ../kubescope-sdk; fi
	$(RUN_ENV) UV_NO_SYNC=1 $(UV) run python tools/dev.py

debug: qt-libs $(UI_PY) ## Start the app with debug logging, Python dev mode and Qt plugin tracing
	KUBESCOPE_DEBUG=1 QT_LOGGING_RULES="qt.qpa.*=true" $(RUN_ENV) $(UV) run python -X dev main.py

preview: qt-libs $(UI_PY) ## Open the UI with fake data, no cluster needed
	$(RUN_ENV) $(UV) run python tools/preview.py

UI_DIR := src/kubescope/ui
UI_FILES := $(wildcard $(UI_DIR)/*.ui)
UI_PY := $(UI_FILES:$(UI_DIR)/%.ui=$(UI_DIR)/ui_%.py)

$(UI_DIR)/ui_%.py: $(UI_DIR)/%.ui
	$(UV) run pyside6-uic $< -o $@

screenshot: $(UI_PY) ## Regenerate every screenshot in docs/screenshots/ from the fake data
	mkdir -p docs/screenshots
	QT_QPA_PLATFORM=offscreen $(UV) run python tools/preview.py docs/screenshots/overview.png overview
	$(MAKE) store-screenshots

store-screenshots: $(UI_PY) ## Render docs/screenshots/store/ (every theme) for the README and the docs
	QT_QPA_PLATFORM=offscreen $(UV) run python tools/store_screenshots.py

designer: qt-libs ## Open the .ui files in Qt Designer
	$(RUN_ENV) $(UV) run pyside6-designer -style fusion $(UI_FILES)

ui: $(UI_PY) ## Regenerate ui_*.py from changed .ui files (run/preview/build do it too)

language: ## Start a new translation: make language CODE=es NAME=Español [RTL=1] (then translate src/kubescope/languages/es.json)
	@test -n "$(CODE)" -a -n "$(NAME)" || { echo "Usage: make language CODE=<code> NAME=<name in that language> [RTL=1]"; exit 1; }
	$(UV) run python tools/i18n.py --new $(CODE) "$(NAME)" $(if $(RTL),--rtl)

i18n: ## Add the new texts of the code to every language file, untranslated, and drop the unused ones
	$(UV) run python tools/i18n.py

appimage: build ## Package the bundle as an AppImage in dist/ (Linux x86_64)
	$(UV) run python tools/build_appimage.py

deb: build ## Package the bundle as a .deb in dist/ (Debian/Ubuntu)
	$(UV) run python tools/build_deb.py

rpm: build ## Package the bundle as an .rpm in dist/ (Fedora; needs rpmbuild)
	$(UV) run python tools/build_rpm.py

arch: build ## Package the bundle for Arch Linux in dist/ (needs zstd)
	$(UV) run python tools/build_arch.py

snap: build ## Package the bundle as a Snap in dist/ (needs snapcraft; Linux x86_64)
	$(UV) run python tools/build_snap.py

docker-build: ## Build the .deb and the AppImage in a clean Ubuntu 22.04 container into dist/ (needs Docker)
	UID=$$(id -u) GID=$$(id -g) docker compose run --rm --build linux-packages

windows-remote: ## Build the Windows packages on GitHub Actions and download them to dist/
	$(UV) run python tools/windows_remote.py

notices: ## Rewrite the third-party license notices from uv.lock (after changing dependencies)
	$(UV) run python tools/third_party_notices.py

changelog: ## Copy CHANGELOG.md into the package, where the app shows it (after editing it)
	$(UV) run python tools/sync_changelog.py

lint: rust-lint ## Run every pre-commit hook on all files (ruff, pyright and the rest), as CI does, and the lint of the Rust port
	$(UV) run --extra dev pre-commit run --all-files --show-diff-on-failure

format: rust-format ## Fix lint issues and format the code with ruff, and the Rust port with rustfmt
	$(UV) run --extra dev ruff check --fix .
	$(UV) run --extra dev ruff format .

# the processes that share the tests, a file each at a time
TEST_WORKERS ?= 3

test: rust-test $(UI_PY) ## Run the tests in TEST_WORKERS processes (3 by default; make test TEST_WORKERS=1 runs them in one), and the tests of the Rust port
	$(UV) run --extra dev pytest -q -n $(TEST_WORKERS) --dist loadfile

test-serial: $(UI_PY) ## Run the tests one after the other, in a single process (slow, the reference)
	$(UV) run --extra dev pytest -q

qt-libs: ## Download and extract the Qt/XCB libraries for Linux
ifeq ($(shell uname -s),Linux)
	$(UV) run --extra dev python tools/fetch_linux_qt_libs.py
else
	@echo "Skipping Linux Qt libraries on $(shell uname -s)"
endif

build: changelog qt-libs $(UI_PY) ## Build the desktop bundle with the XCB library
	$(UV) run --extra build pyinstaller --noconfirm KubeScope.spec
ifeq ($(shell uname -s),Linux)
	$(UV) run python tools/bundle_notices.py
endif

rust-build: ## Build the Rust port in release mode into rust/target/
	$(CARGO) build --manifest-path $(RUST_MANIFEST) --workspace --release

rust-lint: ## Check the format of the Rust port and run clippy, with every warning an error
	$(CARGO) fmt --manifest-path $(RUST_MANIFEST) --all --check
	$(CARGO) clippy --manifest-path $(RUST_MANIFEST) --workspace --all-targets -- -D warnings

rust-format: ## Format the Rust port with rustfmt
	$(CARGO) fmt --manifest-path $(RUST_MANIFEST) --all

rust-test: ## Run the tests of the Rust port (no cluster needed: they use a fake one)
	$(CARGO) test --manifest-path $(RUST_MANIFEST) --workspace

rust-clean: ## Remove the build artifacts of the Rust port
	$(CARGO) clean --manifest-path $(RUST_MANIFEST)

clean: rust-clean ## Remove build artifacts and the test cache
	rm -rf build dist .pytest_cache