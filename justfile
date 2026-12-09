set shell := ["bash", "-euo", "pipefail", "-c"]

default:
    @just --list

# Everything CI checks.
check:
    cargo fmt --all --check
    cargo clippy --workspace --all-targets --all-features -- -D warnings
    cargo test --workspace --all-features
    RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --all-features
    cargo deny check

# Tests (mock site only; nothing talks to leekwars.com).
test:
    cargo test --workspace --all-features

# Read-only smoke test against leekwars.com across every account (tokens from ../.env).
smoke:
    LW_LIVE_SMOKE=1 cargo test -p manager-core --all-features --test live_smoke -- --nocapture

# A light build without the lab integration (no build validation, no generator).
check-light:
    cargo clippy -p manager-core -p manager-store --all-targets -- -D warnings
    cargo test -p manager-core -p manager-store

# Install `lw`.
install:
    cargo install --locked --path crates/manager-cli

# Serve the book.
book:
    mdbook serve --open
