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

# Keep this package list in sync with the workspace members in Cargo.toml.
# Format editor packages without touching vendor dependencies.
fmt *args:
    cargo fmt \
        --package ra2-map-editor \
        --package ra2-map-document \
        --package ra2-map-assets \
        --package ra2-map-scene \
        --package ra2-map-render \
        --package ra2-map-io \
        --package ra2-map-app \
        --package ra2-map-editing \
        --package ra2-map-ui \
        --package ra2-map-voxel \
        --package ra2-map-release {{args}}

# Check editor formatting without modifying files.
fmt-check: (fmt "--check")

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
    python tools/check_i18n.py

# Run formatting, translation, strict Clippy, and Rust test checks in order.
check: fmt-check check-i18n clippy test

# Build and package the editor. Defaults to the native target and Cargo version.
release $RA2_RELEASE_TAG="" $RA2_RELEASE_TARGET="":
    cargo run --locked -p ra2-map-release
