set windows-shell := ["pwsh", "-NoLogo", "-NoProfile", "-NonInteractive", "-Command"]

# List available development commands.
default:
    @just --list

# Build all editor workspace packages.
build:
    cargo build --locked --workspace

# Run the editor with optional command-line arguments.
run *args:
    cargo run --locked --bin ra2-map-editor -- {{args}}

# Run the editor with opt-in native-window smoke instrumentation.
smoke *args:
    cargo run --locked --features smoke-test --bin ra2-map-editor -- {{args}}

# Format all editor workspace packages.
fmt:
    cargo fmt --all

# Check workspace formatting without modifying files.
fmt-check:
    cargo fmt --all -- --check

# Run strict Clippy checks for every workspace target.
clippy:
    cargo clippy --locked --workspace --no-deps --all-targets -- -D warnings

# Run strict Clippy checks for every target in one package.
clippy-package package:
    cargo clippy --locked -p {{package}} --no-deps --all-targets -- -D warnings

# Test the workspace using the same thread count as CI.
test:
    cargo test --locked --workspace -- --test-threads=1

# Test one package with optional Cargo arguments or a test-name filter.
test-package package *args:
    cargo test --locked -p {{package}} {{args}} -- --test-threads=1

# Validate translation keys and placeholders.
check-i18n:
    cargo run --quiet --locked -p ra2-map-source-tools -- check-i18n

# Refresh the offline UI command catalog, or pass --check to verify it.
update-ui-commands *args:
    cargo run --quiet --locked -p ra2-map-source-tools -- update-ui-commands {{args}}

# Test source analysis and verification helpers without launching a game client.
test-tools:
    cargo test --locked -p ra2-map-source-tools
    dotnet run tools/tests/verification_tests.cs

# Local manual check only (not CI): test preview tools and enforce the C#-only inventory.
test-preview-tools:
    dotnet run tools/tests/preview_tools_tests.cs

# Run formatting, translation, strict Clippy, and Rust tests in order.
check: fmt-check check-i18n clippy test

# Build and package the editor. Defaults to the native target and Cargo version.
release $RA2_RELEASE_TAG="" $RA2_RELEASE_TARGET="":
    cargo run --locked -p ra2-map-release

# Preview the GitHub release description without building the editor.
release-notes $RA2_RELEASE_TAG="":
    @cargo run --quiet --locked -p ra2-map-release -- --notes
