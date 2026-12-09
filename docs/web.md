# Web app

`lw serve` runs the manager as a local website: a JSON API over the same core as `lw`
(`manager-server`, axum) and a Leptos frontend (`manager-web`, compiled to WebAssembly).
Every account write is still a plan computed by the core, shown in full and confirmed by
hand (or by a pre-approval), and read-only mode is the core's.

## Run it

```sh
just web                          # build the frontend into crates/manager-web/dist
lw serve                          # 127.0.0.1:7317, opens the browser
lw --read-only serve --port 7400  # everything is a dry run
lw serve --no-open                # only print the one-time link
just serve                        # build, then serve read-only (WRITE=1 just serve to allow writes)
just demo                         # build, then serve a mock site with made-up accounts
```

`lw serve` prints the address and a **one-time launch link**
(`http://127.0.0.1:7317/#launch=<token>`) and opens the browser on it. The page exchanges the
token for the API key of this server run and keeps the key in the tab's storage for this
origin; reloading or opening other tabs of the same address stays connected. The link works
once: to connect another browser, restart `lw serve`. Stopping the server (Ctrl-C) ends every
connection, since the next run draws new keys.

The frontend is served from `--web-dir`, `LW_WEB_DIR`, or this checkout's
`crates/manager-web/dist`. Without it the server says how to build it; the API runs anyway.

## How a request flows

```text
browser (manager-web, WASM)                          manager-server (axum, 127.0.0.1)
  page → Api (typed calls, manager-protocol types)     guard: Host, Origin, Sec-Fetch-Site,
       → Transport (fetch; Tauri IPC later)    ──►            API key, CSRF rules
                                                       handler → manager_core::Manager
                                                       core value → protocol value (same JSON)
  page ◄── JSON (plans, reports, errors)       ◄──     never a credential
```

`manager-protocol` holds the shared types: plain `serde` structs (WASM-clean) whose JSON is
the core's, field for field (the server converts by JSON and its tests compare both sides).
Its `routes` module is the API's list of paths.

## Security model

The server runs for one user on one machine. It must not let anything else act on the
accounts: not another machine, not another local user, not a web page the user happens to
visit, not another local service.

| Threat | Defence |
|---|---|
| Another machine on the network | Listens on `127.0.0.1` only; any other address (`0.0.0.0`, a LAN address, `::`, `::1`, `127.0.0.2`) is refused at start |
| Another local user or process connecting to the port | Every `/api` call needs the **API key** (`x-lw-key` header): 256 random bits drawn at each start, compared in constant time, never printed |
| Someone else using the launch link | The link's token works **once** and only gives the key to whoever uses it first; a user who sees "link already used" knows. It is in the URL **fragment**, which browsers never send to a server (no request line, no log, no `Referer`). The browser is opened on a **launch file** readable by the user only (mode 0600, in `$XDG_RUNTIME_DIR`), not on the URL, so the token is not on a command line other users can list; the file is deleted once the token is used and when the server stops |
| A web page the user visits (CSRF) | The key is a custom header: a cross-site form cannot send it, and a cross-site `fetch` with it needs a CORS preflight, which the server never grants (no CORS headers at all). State-changing calls also need a JSON body and an `Origin` header equal to the server's own |
| DNS rebinding (a site whose name resolves to 127.0.0.1) | `Host` must be `127.0.0.1:<port>` or `localhost:<port>` on every request, static files included |
| Another local site in the browser (`127.0.0.1:<other port>`) | It is the same *site* but not the same *origin*: `/api` calls need `Sec-Fetch-Site: same-origin` (or `none`) and an `Origin` equal to this server's. The key is kept in origin-scoped storage, which other ports cannot read. Cookies were rejected precisely because they are shared across ports (M-014) |
| Script injection in the page | Strict CSP: scripts and styles from the server only, no inline script, `wasm-unsafe-eval` for the WASM; no framing (`frame-ancestors 'none'`, `X-Frame-Options: DENY`); `nosniff`, `no-referrer`. Leptos escapes every text it renders |
| Leaking credentials to the page | API keys and session tokens stay in the core: plans, reports, errors and logs hold none. A session login posts the password to the local server, which hands it to the core once (zeroized buffer) and returns only the session's status; the token goes to the OS keyring |
| Reading local files through the API | The API takes no local path: the AI comparison uses `[workspace] ai_dir`, the harvest `[workspace] fights_dir`. Static files are resolved inside the dist directory only (no `..`, no hidden files) |

Not covered: processes running as the same user (they can read the `.env` file and the
keyring anyway), and a compromised browser.

Every account write remains plan → confirm in the core (D-017, M-002): the page shows the
plan's exact calls (credential, scope, method, endpoint, every parameter), the changes, the
risks (costs, forge odds, session use), the warnings, the expiry and the input hash.
Confirming takes two presses; the core then recomputes the plan and refuses if anything
changed. Read-only mode (`--read-only`) makes every plan a dry run that cannot be confirmed
and refuses logins.

## Pages

- **Accounts** (`1`): every account as a card: farmer, habs, crystals, key tier, session
  opt-in; its leeks with level, talent, unspent capital (highlighted when not zero) and AI
  path (highlighted when outside the deployed folder); the AI deployment's health (folder
  present, files that do not compile, leeks running another AI, last pull). An account that
  fails shows its error without hiding the others.
- **Leek detail** (from a leek's name): characteristics with and without components,
  weapons, chips, components by slot (with their alterations), the worn loadout in
  lab-loadout's format (capital inferred) and what it does not explain; the account's
  **saved loadouts**, each with "Plan applying it"; a build box (official export or
  lab-loadout TOML/JSON); plans for assigning an AI and for a restat.
- **Plans** (`2`): pending plans in full with Confirm / Discard; every stored plan (open one
  to see it); the local history (planned, executed, failed, stale, expired, discarded,
  logins, with what was spent).
- **AI sync** (`3`): the deployed folder (from the config, editable), the comparison of every
  account's folder with the local tree (same, differing, only local, only on the account,
  last pull) and one pull plan for every account (merge or rebase).
- **Inventory & market** (`4`): habs, crystals, restat potions (admin ones apart), alteration
  items, every inventory list (worn copies on demand); the market with prices in habs and
  crystals and the copies owned, searchable; "Plan purchase" with quantity and currency.
- **Forge** (`5`): a component (free or worn) and a recipe from the alteration items owned;
  "Preview odds" asks the server (success and break probabilities, rolls); "Plan the
  alteration" is enabled only for the previewed recipe, when it fits and its break
  probability is within the cap (`[forge] max_break_percent`); the core refuses it otherwise.
- **Fights** (`6`): the account's recent fights (type, context, result, sides, a link to the
  fight on leekwars.com); "Harvest every account" adds missing finished fights to the corpus
  (counts only when read-only); "Reproduce" on a finished fight plans an official test fight
  with the same conditions (options: AI for unknown leeks, explicit map), and the
  reproductions that ran show their official link and comparison (see
  [Fight reproduction](share.md)).
- **Sessions** (`7`): each account's session (opted in, stored, accepted by the site); log in
  (login, password, and the two-factor code when asked) and out.
- **Routines** (`8`): the config's routines (steps, problems, last runs); "Preview (dry run)"
  shows what each item would do (run under a pre-approval, or need approval) and, for garden
  steps, each account's shares (fights per leek, farmer and composition, with the behavior's
  note, reserved fights); "Run…" (two
  presses) runs it: pre-approved plans run, the others wait on the Plans page; the reports of
  recent runs (with their level-ups, loot and unlocks).
- **Garden & tournaments**: on each account card (opened on demand: it reads every leek) the
  leeks flagged for re-optimisation (with what the last re-optimisation found) and an
  "Optimise" button each (`POST /api/accounts/{account}/leeks/{leek}/optimize`: the lab's
  planner runs on the server, minutes, then its plan opens in the overlay with the evidence in
  its risks, or why there is none), today's loot, then the
  fights left, the farmer's, leeks' and compositions' registrations with a plan button each,
  farmer and team fight plans (count, opponent policy, pacing), a fight pack plan ("Buy a
  fight pack…", habs), "register everything"; on the leek page, the leek's tournament and
  battle royale registrations, solo fight plans (count, opponent policy, pacing) and the
  opponents offered now.

A new plan opens in an overlay over the page (`Esc` closes it; it stays on the Plans page).
The theme follows the system and toggles with `t` or the Theme button; every control is a
native button, link or form field, focus is visible, and `1`–`8` switch pages when no field
has the focus.

## Build and checks

- **Build**: `just web` runs `cargo build -p manager-web --target wasm32-unknown-unknown
  --profile wasm-release`, then the `wasm-bindgen` CLI (`--target web`), and copies
  `crates/manager-web/static/` (page, styles, loader, icon) into `dist/`. The CLI must be the
  version of the `wasm-bindgen` crate in `Cargo.lock` (the recipe checks it:
  `cargo install wasm-bindgen-cli --version <that version>`). `trunk` is not needed. No CDN:
  the page loads only files the server serves.
- **CI** builds `manager-protocol` and `manager-web` for `wasm32-unknown-unknown` with plain
  cargo (no bundling, no browser) besides the usual fmt, clippy, tests, docs and cargo-deny.
- **Tests**: `manager-server/tests/api.rs` runs the server against the mock site of
  `manager-core`'s tests: binding beyond 127.0.0.1 refused, wrong `Host`, cross-origin and
  cross-site calls, missing or wrong key, CSRF rules, the one-time launch token and its file,
  security headers and static files, then every API route (reads, plan → confirm → conflict
  on a second confirm, discard, expiry, refusals, read-only dry runs, forge cap, session login
  without the token ever in an answer, AI status, harvest). `manager-protocol/tests` checks
  the JSON shapes; `manager-web` tests its pure helpers natively.
- **Headless smoke**: `just web-smoke` (Node 22 or later and a Chromium: `$CHROME`, the
  `PATH` or a Playwright download) starts the demo and drives the built frontend: connect
  with the launch link, reload, plan and confirm an AI assignment in two presses, history,
  a purchase plan and its discard, forge odds then a plan, AI comparison, harvest, sessions,
  keyboard and theme, no script error. `SHOTS=dir` keeps a screenshot of each step.
- **Manual check** (without Chromium): `just demo`, open the printed link, and walk the same
  steps; then `lw --read-only serve` on the real accounts and check the dashboard.

## Next

The desktop shell (Tauri) will install its own `Transport` (IPC) into the same frontend; the
TUI is a separate front-end over the core. A LeekScript editor (`leekscript-wasm`,
`leekscript-fmt`) and the fight viewer can be embedded in pages later.
