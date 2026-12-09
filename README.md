# leekwars-manager

Account manager of an **unofficial** Rust toolkit for [Leek Wars](https://leekwars.com): one
application core for several accounts (leeks and loadouts, AI sync through the site's git
client, inventory and market, the forge, fight harvest, garden fights, tournament registrations
and daily routines), with every account write going
through **plan → confirm**. Part of the multi-repo project described in
[leekwars-dev](https://github.com/NyalephTheCat/leekwars-dev).

| Crate | What it does |
|---|---|
| [`manager-core`](crates/manager-core) | The application core every front-end calls: accounts (API keys never leave it), the plan → confirm engine (hashed inputs, 15-minute expiry, execute-once, local log, read-only mode, pre-approvals), per-call credentials by endpoint scope (API key tier or logged-in session), features: leeks and loadouts, restats, AI sync, inventory and market, forge, git, fight harvest, fight reproduction on the site, sessions, garden fights, tournament and battle royale registrations, routines |
| [`manager-store`](crates/manager-store) | Local state: TOML config, SQLite (accounts index, plans, log, AI deployments), paths |
| [`manager-protocol`](crates/manager-protocol) | The JSON shared by the server and the web frontend (plain `serde`, native and WASM) |
| [`manager-server`](crates/manager-server) | The local web app's server: axum on 127.0.0.1 only, per-process API key from a one-time launch link, Host/Origin/CSRF checks, serves the frontend |
| [`manager-web`](crates/manager-web) | The web frontend (Leptos, client-side, WASM): accounts, leeks, plans, AI sync, inventory and market, forge, fights, sessions, routines |
| [`manager-cli`](crates/manager-cli) | `lw`, the command line (and `lw serve`) |

Next: the TUI and the desktop shell (Tauri around `manager-web`), all over the same core.

```sh
cargo install --locked --path crates/manager-cli
lw accounts                                   # from LEEKWARS_TOKEN_<NAME> and the config
lw leeks --account main
lw loadout show --leek MyLeek --account main
lw loadout apply builds/strength.toml --leek MyLeek --account main   # prints a plan
lw loadout optimize --leek MyLeek --account main --dry-run           # the lab's planner: fights, then a plan
lw plan confirm 3fa2c1d0                      # recomputed, hash-checked, executed once
lw ai pull --folder verdant                   # all accounts, one plan
lw --read-only fights harvest                 # dry run: counts only
lw daily                                      # fights left, registrations
lw routine run daily --dry-run                # what the routine would run or leave to you
lw routine install-timer daily --at 08:00     # a systemd user timer (not enabled)
just web && lw serve                          # the local web app (one-time link, 127.0.0.1)
```

Configuration (`~/.config/leekwars-manager/config.toml`), the safety model, the CLI and the
session design: [`docs/`](docs/introduction.md) (`mdbook serve`).

## Development

```sh
just check        # fmt, clippy, tests (mock site), docs, cargo-deny
just smoke        # read-only smoke test against leekwars.com (tokens from ../.env)
just check-light  # without the lab integration
just web          # build the web frontend (cargo + wasm-bindgen CLI)
just demo         # the web app over a mock site with made-up accounts
just web-smoke    # headless browser smoke test of the frontend against the demo
```

Tests run against a local mock of the site: no test logs in or writes to a real account.

## Licence

Dual-licensed under either of [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your
option. Not affiliated with Leek Wars.
