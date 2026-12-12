set shell := ["bash", "-euo", "pipefail", "-c"]

# Full builds and suites run as one heavy job (leekwars-dev/bin/heavy: machine-wide lock,
# memory cap); plain commands where heavy is not installed (CI).
heavy := `command -v heavy || echo env`

default:
    @just --list

# Everything CI checks.
check:
    {{heavy}} {{just_executable()}} -f {{justfile()}} _check

_check:
    cargo fmt --all --check
    cargo clippy --workspace --all-targets --all-features -- -D warnings
    cargo test --workspace --all-features
    RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --all-features
    cargo build --target wasm32-unknown-unknown -p manager-protocol -p manager-web
    cargo deny check

# Tests (mock site only; nothing talks to leekwars.com).
test:
    {{heavy}} {{just_executable()}} -f {{justfile()}} _test

_test:
    cargo test --workspace --all-features

# Read-only smoke test against leekwars.com across every account (tokens from ../.env).
smoke:
    LW_LIVE_SMOKE=1 cargo test -p manager-core --all-features --test live_smoke -- --nocapture

# A light build without the lab integration (no build validation, no generator).
check-light:
    {{heavy}} {{just_executable()}} -f {{justfile()}} _check-light

_check-light:
    cargo clippy -p manager-core -p manager-store --all-targets -- -D warnings
    cargo test -p manager-core -p manager-store

# Build the web frontend into crates/manager-web/dist (cargo + wasm-bindgen; no trunk needed).
# The wasm-bindgen CLI must be the version of the wasm-bindgen crate in Cargo.lock.
web:
    #!/usr/bin/env bash
    set -euo pipefail
    want=$(cargo pkgid -p wasm-bindgen 2>/dev/null | sed 's/.*[@#]//')
    have=$(wasm-bindgen --version 2>/dev/null | awk '{print $2}' || true)
    if [ "$want" != "$have" ]; then
        echo "need wasm-bindgen CLI $want (found: ${have:-none}): cargo install wasm-bindgen-cli --version $want" >&2
        exit 1
    fi
    t=$(cargo metadata --format-version 1 --no-deps | jq -r .target_directory)   # shared in the umbrella
    cargo build -p manager-web --target wasm32-unknown-unknown --profile wasm-release
    mkdir -p crates/manager-web/dist
    find crates/manager-web/dist -mindepth 1 -delete
    wasm-bindgen --target web --no-typescript --remove-name-section --remove-producers-section --out-dir crates/manager-web/dist --out-name manager_web \
        "$t/wasm32-unknown-unknown/wasm-release/manager_web.wasm"
    cp crates/manager-web/static/* crates/manager-web/dist/
    ls -l crates/manager-web/dist

# Serve the web app (read-only unless WRITE=1); builds the frontend first.
serve *ARGS: web
    cargo run -p manager-cli -- {{ if env_var_or_default("WRITE", "") == "1" { "" } else { "--read-only" } }} serve {{ARGS}}

# Serve the web app over a mock site with made-up accounts (no real account involved).
demo: web
    cargo run -p manager-server --features lab --example demo

# Headless smoke test of the built frontend against the demo (needs Node >= 22 and Chromium;
# CHROME=/path/to/chrome to pick one; SHOTS=dir to keep screenshots).
web-smoke: web
    #!/usr/bin/env bash
    set -euo pipefail
    t=$(cargo metadata --format-version 1 --no-deps | jq -r .target_directory)   # shared in the umbrella
    cargo build -p manager-server --features lab --example demo
    work=$(mktemp -d)
    DEMO_PORT=${DEMO_PORT:-7499} "$t/debug/examples/demo" > "$work/demo.log" 2>&1 &
    demo=$!
    trap 'kill $demo 2>/dev/null || true; rm -f "$work/demo.log"; rmdir "$work"' EXIT
    for _ in $(seq 1 100); do grep -q 'launch link' "$work/demo.log" && break; sleep 0.2; done
    url=$(grep -o 'http://127.0.0.1:[0-9]*/#launch=[0-9a-f]*' "$work/demo.log")
    if [ -n "${SHOTS:-}" ]; then mkdir -p "$SHOTS"; fi
    node scripts/web-smoke.mjs "$url" ${SHOTS:-}

# Install `lw`.
install:
    {{heavy}} {{just_executable()}} -f {{justfile()}} _install

_install:
    cargo install --locked --path crates/manager-cli

# Serve the book.
book:
    mdbook serve --open
