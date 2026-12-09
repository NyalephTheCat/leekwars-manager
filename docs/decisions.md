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
