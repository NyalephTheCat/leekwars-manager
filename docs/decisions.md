# Decisions

Local decisions of this repo. Project-wide decisions:
[leekwars-dev decisions log](https://nyalephthecat.github.io/leekwars-dev/decisions.html)
(D-016 manager architecture, D-017 account write safety, D-018 AI sync through git, D-039
manager first and sessions for what keys cannot do).

## M-001 — The core owns logic and credentials; first slice is store, core and CLI · 2026-12-09

`manager-core` is the only place with domain logic and the only holder of credentials; it
returns serialisable values (plans, outcomes, reports) that any front-end renders. Slice 1 has
`manager-store`, `manager-core` and `manager-cli` (`lw`); `manager-protocol`, `manager-server`
and `manager-web` come next on the same API, then the TUI and the desktop shell. Internal
crates are `publish = false` (D-002 naming).

## M-002 — Plan → confirm: hashed inputs, recompute, atomic claim · 2026-12-09

A plan's hash is SHA-256 over the canonical JSON (keys sorted) of the request, the account
state it read (only the fields the action depends on) and its calls, credential included.
Confirmation recomputes the plan from the stored request (build text, not path) and refuses on
any difference (state `stale`); it claims the plan with a conditional `UPDATE` so it runs at
most once; a failed call stops the plan and failed plans are never retried. Dependent calls
reference an earlier answer by JSON pointer (`set_id` from `loadout/create`) instead of being
computed at confirmation. Rejected: executing the recomputed calls without comparing (the user
confirmed what they saw), retries (an account write half done must be looked at).

## M-003 — Build rules come from lab-loadout, behind the `lab` feature · 2026-12-09

The manager holds no game rule: loadout model, import of the worn loadout (capital inferred),
validation and the account check (owned copies, restat potions) are lab-loadout's. Depending
on it is **not clean**: `lab-loadout` pulls `lab-arena`, `lab-ledger` (PostgreSQL client), the
generator (`leekwars-engine`, `leekwars-batch`…) and the LeekScript toolchain for features the
manager does not use. Hence the `lab` feature (on by default in `lw`; off, applying a build is
refused). Recommended next step: move `items`, `rules`, `loadout` (minus `to_build` and
`hash`), `validate`, `import`, `avail` and `alter` — which use only `leekwars-data`, `serde`
and `toml` — into a `leekwars-loadout` crate in leekwars-core; lab-loadout re-exports them and
keeps search, evaluation and storage; the manager then depends on core only.

## M-004 — Pins until the tags exist · 2026-12-09 · superseded

The manager needs leekwars-core 0.1.2 (typed account endpoints, 429 retry) and leekwars-lab,
which has no tag. Cargo must fetch a git dependency's original source even when patched, so
until they are tagged the manifest asks for `version = "0.1.2"` on tag `v0.1.1` (only the
local patch satisfies it) and pins lab by commit. When core `v0.1.2` and lab `v0.1.0` are
tagged, switch both to `tag =` (CI needs it).

*Superseded the same day:* core `v0.1.2` and lab `v0.1.0` are tagged; the manifest depends on
those tags as D-005 asks.

## M-005 — Credentials per call from the endpoint's scope · 2026-12-09

Each endpoint has a scope (`base` < `player` < `account`, or `session`) in the site's service
list. Accounts declare their key's tier (`key_scope`); a call uses the key when the tier
reaches the scope, else the session, else planning fails with what is missing. The scopes of
the endpoints the manager calls are a table in `manager-core` (checked against the live
service list by the smoke test). Rejected: trying the key and falling back on `401` (a write
attempt to learn permissions), fetching the service list on every run.

## M-006 — Sessions in the OS keyring, opt-in, password never stored · 2026-12-09

`farmer/login-token` gives a session token; it goes to the OS keyring (`keyring` 4), never to
a file. Sessions are opt-in per account, must belong to the same farmer as the account's key,
and the password is zeroized after the one login call. Tests use an in-memory store and a
mock site only. `keyring`'s Secret Service store is on zbus 5, whose helper crates are flagged
unmaintained (merged into zbus 6): those three advisories are ignored in `deny.toml` until
keyring moves to zbus 6. Rejected: storing the password (re-login without asking), an
encrypted file (another secret to manage), the kernel keyutils store (lost at reboot).

## M-007 — Pre-approvals never spend by default · 2026-12-09

A pre-approval's habs, crystals and potion limits default to 0, its daily count comes from the
local log, and a pre-approved plan is still computed, stored, hash-checked and logged.

## M-008 — Forge plans carry the server's preview · 2026-12-09

A forge alteration is planned with `component/alteration-preview` (success and break
probabilities, rolls, fits); plans that do not fit are refused and the odds are part of the
plan's changes and hash. The alteration is never sent without a fresh preview.

## M-009 — Applying a build: `loadout/create` + `loadout/apply` · 2026-12-09

The path the owner verified with API keys (incl. `use_restat=true`; the server picks the
restat potion, admin first). It leaves a saved loadout `lw <build name>` on the account.
`loadout/apply-data` would avoid that but is not verified yet.

## M-010 — SQLite through rusqlite · 2026-12-09

A small local database: synchronous `rusqlite` (bundled SQLite) behind a mutex, migrations by
`user_version`, read-only runs open it with `SQLITE_OPEN_READ_ONLY` (or use memory). Rejected:
`sqlx` (async and compile-time-checked queries for a dozen simple statements), JSON files (no
atomic claim for execute-once).

## M-011 — Fight harvest is read-only on the site · 2026-12-09

The harvest reads the farmer and leek histories, fetches the finished fights missing from
every set of the corpus, stores the verbatim `fight/get` bodies with `leekwars-fightlog`'s
corpus writer and adds the ids to `sets/mine.ids`. It is not an account write (no plan), but
it is a local write: read-only runs only count.

## M-012 — Clones of public https URLs only · 2026-12-09

Plans and the log keep every parameter, so a clone URL with credentials would leak a secret
into them; such URLs are refused. Private repositories (D-018's per-repo read-only token) need
a secret-aware parameter, left for a later slice.

## M-013 — The local web app is a thin front-end; the protocol mirrors the core's JSON · 2026-12-09

`manager-server` (axum) turns each route into one call on `Manager` and sends its value;
`manager-web` (Leptos, client-side) renders it. `manager-protocol` holds plain `serde` types
whose JSON is exactly the core's (the server converts core → protocol through JSON, and its
tests compare both serialisations), plus the API's own types (status, dashboard, request
bodies, errors) and the list of routes. It depends on `serde` only, so it builds for WASM.
Rejected: the core depending on the protocol for its types (the core's types carry
behaviour and foreign conversions; one crate per concern keeps the WASM side free of
tokio, SQLite and the keyring), server functions (`server_fn` ties the API to Leptos and
hides it from other front-ends).

## M-014 — Web authentication: one-time launch token in the fragment, API key in a header · 2026-12-09

At each start the server draws a launch token and an API key (32 random bytes each). The
launch link carries the token in the URL fragment; the page exchanges it once
(`POST /api/auth/exchange`) for the key, keeps the key in this origin's storage and sends it
as `x-lw-key` on every call. The browser is opened on a 0600 launch file (in
`$XDG_RUNTIME_DIR`), not on the URL, so the token is never on a command line. Also: `Host`
must be the server's (DNS rebinding), `Origin`, when sent, the server's own, `/api` calls
`Sec-Fetch-Site: same-origin`, state-changing calls an `Origin` and a JSON body, no CORS,
strict CSP. Rejected: an HttpOnly cookie (cookies are shared by every port of 127.0.0.1, so
any other local server the browser visits would receive it, and it would need its own CSRF
token), the token in the query string (server logs, history, `Referer`), a fixed key in the
config (another secret on disk).

## M-015 — Forge cap in the core; the preview is a read · 2026-12-09

`[forge] max_break_percent` (default 2) caps the break probability an alteration may be
planned with; above it planning is refused, for every front-end. 2 % is the cap the lab's forge
planner uses (`lab plan forge`): at or below 25 % of a component's capacity, useful alterations
preview at 0.04–0.5 % break, so a higher cap only admits the attempts the forge model warns about
(beyond the 25 % threshold, TP/MP). Raise it in the config deliberately. `Manager::forge_preview`
returns the server's preview (odds, rolls, fits) and whether planning would be blocked, and
`Manager::forge_catalog` the components and alteration items; the web page previews before
it offers to plan.

## M-016 — Plans carry a title and risks · 2026-12-09

The core adds to each plan a one-line `title` and `risks` (habs, crystals and potions spent,
forge success and break odds, session use), so front-ends show the same summary. Both are
derived from the plan and not part of its hash; stored plans without them still load.

## M-017 — Frontend: Leptos 0.8, cargo + wasm-bindgen, served from a directory · 2026-12-09

Leptos 0.8 is the current stable release (0.9 is a release candidate). The frontend builds
with plain cargo for `wasm32-unknown-unknown` and the `wasm-bindgen` CLI (`just web`), which
works without `trunk`; CI builds the WASM crates with cargo only. The server reads the built
files from a directory (`--web-dir`, `LW_WEB_DIR`, or the checkout's `dist`) rather than
embedding them, so the Rust build never depends on the WASM build. The page loads no external
resource. Saved loadouts are applied by turning them into the official loadout format (what
`Request::LoadoutApply` already accepts) in the core.
