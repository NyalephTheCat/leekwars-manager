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

## M-018 — Fight reproduction: test leeks, the seed's map, one plan · 2026-12-09

A fight is reproduced on the site as one `fight.reproduce` plan (D-019): a test leek per leek
(characteristics as fought, components folded in, weapons and chips), a test scenario with
the fight type and seed, the leeks added in fight-entity order with an AI file of the
account, then `ai/test-scenario`. **No map by default**: the official generator draws the
random map (obstacles, starting cells) from the seed, so leaving the map out reproduces it
with the same random sequence; an explicit test map (fixed maps, `--explicit-map`) gives
exact cells but skips those draws, so later random events differ. AIs: `--ai` for all, else a
managed account's leek uses its current AI (the record does not name the AI), else
`--fallback-ai`; without one the fight is not shareable. What a test scenario cannot hold
(bosses, chests, turrets, war/chest-hunt/colossus fights, limits) is reported as blocking, the
rest as approximations listed with the plan. Ids answered by earlier calls are referenced as
before, and inside JSON parameters through `ParamValue::Json` (the map id in the scenario
data). Results are read later (`lw fight result`, `GET /api/reproductions/{plan}`) from the
stored outcome and compared with the source action by action. Rejected: the owner's real
leeks in the scenario (their build today is not the fight's, and mixing real and test leeks
may change the entity order), approximating unshareable fights, deleting the created test
leeks after the run (an extra write with no verified effect on the shared fight).

## M-019 — Garden fights: one call per fight, the opponent chosen at execution · 2026-12-09

A `garden.fight` plan has one `garden/start-*-fight` call per fight whose `target_id` is a
`ParamValue::Opponent` (target and policy): the executor reads the opponents offered just
before the call and applies the policy (`weakest` by default, `suggested`, `strongest`,
`predictor` through the pluggable `OpponentPredictor` trait for a lab model, or the site's
LW+-only `batch` endpoints), and records the opponent in the call's answer. The plan's hash
covers the fights left, the target and the policy, not the opponents. Starts refused with
`already_has_fight_in_generation` are retried (2 s, 15 times). Rejected: choosing the
opponents at planning (the offer changes with every fight and on every read, so the
confirmation's recomputation would always find the plan stale, and a target must be in the
current offer), batches by default (LW+ only, and no opponent choice).

## M-020 — Pre-approvals cap garden fights per account and day · 2026-12-09

`[[preapproved]] max_fights` bounds the garden fights one account may start in 24 hours
under the entry, this plan's included, counted from the plans run (successful start calls; a
batch call counts its size). Like the spending limits it defaults to 0 (M-007): an entry for
`garden.fight` without it covers nothing. `max_per_day` keeps counting plan executions of the
action across accounts. Rejected: counting the site's remaining fights (it also moves with
fights started by hand, and the limit is about what runs unattended).

## M-021 — Routines run through plans, once a day; systemd timers, no daemon · 2026-12-09

A `[[routine]]` is a list of steps (actions with options) checked before it runs. Each step
expands into requests per account, leek or composition; each is previewed, then submitted:
what a pre-approval covers runs at once, the rest stays a pending plan (or, `--unattended`, is
not planned and is reported as needing approval). Idempotence per day (the
`[daily] timezone`, Paris by default, when the game's day starts) comes from per-item events
in the store: an executed item is skipped, a garden step tops its count up to the day's
target, a pending plan is reused; a lock keeps two runs of a routine apart; each run's report
is stored. Scheduling is the system's: `lw routine install-timer` writes a systemd user
service (`lw routine run <name> --unattended`) and timer (`Persistent=true`) and prints the
`systemctl --user enable --now` command without running it. Rejected: a manager daemon or an
in-process scheduler (a long-lived process holding credentials, and its own lifecycle to
supervise), cron (no catch-up after a missed day, no journal), unattended runs leaving
pending plans nobody will see (they expire unseen).

## M-022 — Incremental harvest through a queue in the store · 2026-12-09

The histories hold about a thousand recent fights per farmer and leek, so a capped harvest
lost the fights it did not reach once they left the window. Missing finished fights are now
queued in the store (`harvest_queue`, with the account that listed them); each run adds the
new ones, fetches the queue (no limit by default, `--limit` caps it), writes the corpus in
chunks of 500 and removes what it wrote; a fetch failing five times is given up. Records
without a date or not finished are not written. Rejected: paging the histories back (the
site offers no paging for them), keeping the backlog in the corpus directory (it is shared
data, the queue is the manager's state).

## M-023 — Garden fights wait for the previous fight; a stale opponent is chosen again · 2026-12-09

A live plan of two solo fights failed on the second with `HTTP 409
error_fight_target_not_in_garden`: its opponent was read while the first fight was still
being generated, and the garden's offer changed once it was. Each start now reads the
opponents just before it, also on every retry; with `pacing = wait` (the default) the
executor first polls the previous fight's `fight/get` until its `status` is 1 or more (the
official client's signal, with its delays: 1 s, +0.5 s, up to 4 s; at most 120 reads, then it
goes on and the site's refusals take over). `target_not_in_garden` and the other
opponent-specific refusals are retried against a newly read opponent (3 times; a refusal
costs no fight). A fight still refused for its opponent, or for the busy site, is reported
and the plan's next fights run; any other error stops the plan as before (M-002's "a failed
call stops the plan" now has this one exception, for garden fights only). `pacing = fast`
skips the polling. Rejected: watching `garden/get`'s fights left (it moves with fights
started by hand and says nothing of the offer), a fixed pause between fights (too short when
the site is busy, wasted otherwise), aborting the plan on the first refused fight.

## M-024 — Fight kinds: behaviors computed when the routine runs, shown in the preview · 2026-12-09

A `garden.fight` step names either a `target` (unchanged) or a `behavior` sharing out each
account's solo and farmer fights (one counter on the site): `solo` (the first of `leeks`
the account has), `farmer`, `solo_balanced`, `balanced` (leeks and farmer), `equalize`
(the leeks below the highest selected level, by level gap; then balanced), `todolist`
(`todo` counts per day). `weights` and `todo` key leeks by name or id plus `farmer`; splits
use largest remainders; `fights = N` is then the account's total. `team = true` adds the
compositions' team fights (`team_keep` per composition, separate from `keep`). Each
fighter's share is still one plan per item (same item keys, so the day's idempotence and
pre-approvals are unchanged), and the step report carries a `Distribution` per account
(fights left, kept, shares, a note) printed by `lw routine run --dry-run` and the web
preview. The checks refuse contradictions (`behavior` with `target`, misplaced `weights` or
`todo`, `solo` without `leeks`…); names matching no leek are a step error at run time.
Opponent policy `random` was added. Rejected: equalize simulating the experience of each
fight (unknown before the fight; re-evaluating at each daily run is enough), one plan per
account holding every kind (pre-approvals and the day's records are per fighter), reusing
`fights = N` per leek with behaviors (a behavior shares a total).

## M-025 — The habs fight pack is its own plan · 2026-12-09

`garden.buy_fights` buys the 50-fight pack (`market/buy-habs-quantity`, `item_id=50fights`)
and uses it (`item/retrieve`, template 265), both `account` scope, as found in the official
client's "no more fights" dialog. It is a separate action and routine step, not an option of
`garden.fight`: a purchase is an account write with its own pre-approval, which needs
`max_habs` (M-007's default 0). The plan's cost is the price the client shows (from the
farmer's total level); nothing is planned while `habs_fights` says it was bought. Rejected:
crystal packs (session only; nothing pre-approves crystals by default either), using packs
already owned without asking (left to the site).

## M-026 — Capital after level-ups: a `leek.capital` step · 2026-12-09

`leek.capital` spends a leek's unspent capital on one characteristic, from its current
value through the price tiers of `leekwars-data`, in one `leek/spend-capital` call (`account`
scope). As a routine step after the garden (whose `wait` pacing leaves the levels up to date)
it spends what level-ups brought; leeks without capital are "nothing to do". A build's
allocation stays `loadout.apply`'s job. Rejected: spending inside the fight plan (a different
action to pre-approve), splitting by ratios across characteristics (one stat per step keeps
the plan readable; several steps with `leeks` cover several leeks).

## M-027 — Reserves are garden fights; team fights by share · 2026-12-09

The garden battle royale and boss fights both take one garden fight (the counter solo and
farmer fights share: the official client decrements `garden.fights` when either starts; a
boss fight costs one per farmer whatever the number of leeks), so a garden step's
`keep_for = { br = N, boss = M }` keeps N + M of those fights on top of `keep`, and the
distribution shows them as `reserved`. `team_share` (a count, a fraction or a percentage,
parsed into `Portion`) takes that part of each composition's team fights of the day (left
plus started today by the step, so a second run tops up to the same part). Both are checked
with the routine (a share without team fights, a share with a per-composition `fights`).
Rejected: reserving leeks (nothing is consumed per leek), a share of the farmer's
`max_team_fights` (team fights are counted per composition).

## M-028 — Boss fights: started only above estimated odds; a heuristic behind a plug-in · 2026-12-09

`garden.boss` (`Request::GardenBoss`) plans one `garden/start-boss-fight` per fight with the
account's leeks (`participants` as a JSON array, at most 8); the start may not name its fight,
which is then found in the farmer's `fight_history`. Planning refuses odds below `min_win`
(default 0.8) and puts them in the plan's risks. The odds come from an installed
`BossPredictor`, else from the built-in estimate over the account's own recorded boss fights
(corpus and the manager's plans): wins of sides at most as strong (fewer leeks, levels
pairwise lower) and losses of sides at least as strong, with Laplace's rule (no evidence:
1/2). The routine step picks, per boss, the participant set with the best odds (more leeks on
ties), then the boss with the best odds × level/100 among those reaching `min_win`.
Rejected for now: simulating the fight (the mobs' AIs and items are server-side; our engine
replays recorded boss fights but the scenario layer cannot build one, and the old rebuilt mob
AIs agree with the real ones on about a third of their choices — a lab simulation can plug in
as a `BossPredictor`), other farmers' fights or the public boss rankings as evidence (other
builds and AIs, and the rankings only list wins), a fixed level gate (a level-98 leek has
beaten the level-100 boss alone). Validation: the private corpus holds four real boss fights,
none of the accounts', so no accuracy could be measured; the first boss fights of an account
are therefore started by hand (`--min-win 0`) until it has evidence.

## M-029 — A level-up stops the leek's fights and flags it for re-optimisation · 2026-12-09

With `wait` pacing the executor reads each generated fight's report (`report.leeks*`: level,
`resources`), or the farmer when there is none. A leek of the account whose level went up
gets a re-optimisation flag in the store (`leek_needs_reopt`: account, leek, name, reason,
from, to, time, cleared; an open level-up flag is widened rather than duplicated) and, with
`stop_on_level_up` (default true), the plan stops: the outcome's `stopped` says why and the
plan still ends `executed`. A routine keeps the run's level-ups and starts no more solo,
farmer or boss fights for those leeks in the run (team fights stop within their plan only);
the next run fights again. `loadout.optimize` re-optimises flagged leeks through the
`LeekOptimizer` hook (the lab's per-leek planner; its API is being written): a proposed build
becomes a `loadout.apply` plan, which clears the leek's flags when it runs; without a hook the
step is refused with "planner not available yet" and the flags stay. `lw daily` and the web
app list the open flags. Rejected: re-optimising inside the fight plan (a build change is its
own plan to confirm), blocking every later fight of a flagged leek until it is re-optimised
(with no planner yet, it would stop the leveling for good).

## M-030 — Loot is the possessions' change over each fight plan; unlocks flag leeks · 2026-12-09

Every executed garden or boss fight plan reads the account's possessions before and after
(free copies of every inventory list plus the copies worn, from `leek/get-private`) and
records the difference (`account_loot`: account, source `plan:<id>`, template, quantity,
time); with `wait` pacing each fight's report drops are recorded too (`fight:<id>`). An
equipment template the account did not own, or a craft that became possible (game data
`schemes`, scheme owned and not consumed, ingredients crafted recursively up to three levels)
of an item it does not own, raises a re-optimisation flag for each leek of a high enough
level (reasons `new item X`, `craft of X now possible`). The outcome, the routine report, `lw
daily` and the web app show the loot and unlocks. Plan-level rather than run-level snapshots,
so that plans confirmed by hand (the owner confirms every plan) are covered. Rejected: the
lab's availability model (`Budget::acquire`; it is behind the `lab` feature and also prices
purchases) for this yes/no check, a run-level diff (it misses plans confirmed after the run,
and counts purchases of other steps as loot).
