# leekwars-manager

Account manager of an **unofficial** Rust toolkit for [Leek Wars](https://leekwars.com): one
application core for several accounts (leeks and loadouts, AI sync through the site's git
client, inventory and market, the forge, fight harvest), with every account write going
through **plan → confirm**. Part of the multi-repo project described in
[leekwars-dev](https://github.com/NyalephTheCat/leekwars-dev).

| Crate | What it does |
|---|---|
| [`manager-core`](crates/manager-core) | The application core every front-end calls: accounts (API keys never leave it), the plan → confirm engine (hashed inputs, 15-minute expiry, execute-once, local log, read-only mode, pre-approvals), per-call credentials by endpoint scope (API key tier or logged-in session), features: leeks and loadouts, restats, AI sync, inventory and market, forge, git, fight harvest, sessions |
| [`manager-store`](crates/manager-store) | Local state: TOML config, SQLite (accounts index, plans, log, AI deployments), paths |
| [`manager-cli`](crates/manager-cli) | `lw`, the command line |

Next: `manager-protocol` and `manager-server` + `manager-web` (local web app), then the TUI and
the desktop shell, all over the same core.

```sh
cargo install --locked --path crates/manager-cli
lw accounts                                   # from LEEKWARS_TOKEN_<NAME> and the config
lw leeks --account main
lw loadout show --leek MyLeek --account main
lw loadout apply builds/strength.toml --leek MyLeek --account main   # prints a plan
lw plan confirm 3fa2c1d0                      # recomputed, hash-checked, executed once
lw ai pull --folder verdant                   # all accounts, one plan
lw --read-only fights harvest                 # dry run: counts only
```

Configuration (`~/.config/leekwars-manager/config.toml`), the safety model, the CLI and the
session design: [`docs/`](docs/introduction.md) (`mdbook serve`).

## Development

```sh
just check        # fmt, clippy, tests (mock site), docs, cargo-deny
just smoke        # read-only smoke test against leekwars.com (tokens from ../.env)
just check-light  # without the lab integration
```

Tests run against a local mock of the site: no test logs in or writes to a real account.

## Licence

Dual-licensed under either of [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your
option. Not affiliated with Leek Wars.
