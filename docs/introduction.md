# leekwars-manager

The owner's account manager: several Leek Wars accounts driven from one place, with every
change to an account planned, shown and confirmed before it happens.

## Architecture

```text
manager-cli (lw) ─────────────┐
manager-web (Leptos, WASM)    │
   └─ HTTP ─► manager-server ─┤  local web app: axum on 127.0.0.1 (`lw serve`)
               (manager-protocol: the JSON both sides share)
manager-tui ──────────────────┤  (later)
manager-desktop ──────────────┘  (later, Tauri around manager-web)
        │
        ▼
manager-core ── plan → confirm engine, accounts and credentials, features
   │      │
   │      └── manager-store: config.toml, SQLite (accounts, plans, log, deployments)
   ├── leekwars-api (leekwars-core): HTTP client, typed endpoints, rate limit
   ├── leekwars-data, leekwars-fightlog (corpus)
   └── lab-loadout, lab-arena, lab-ledger (feature `lab`): loadout model and game rules,
       the per-leek re-optimisation (fights on the generator, the lab's opponent pools)
```

- **One core** (D-016, M-001). Front-ends hold no logic: they turn arguments into calls on
  `manager_core::Manager` and render the serialisable values it returns (`Plan`, `Outcome`,
  `AccountSummary`, `LeekDetail`, `InventoryReport`, `AiStatus`, `HarvestReport`…).
- **Credentials stay in the core**: API keys (from `LEEKWARS_TOKEN_<NAME>`) and session
  tokens (OS keyring) are never serialised, logged, stored in files or sent to a front-end.
- **Async at the edge** (D-016): the core is tokio-based (it is an I/O edge); the store is
  synchronous SQLite behind a mutex.

## Features

| Feature | Reads | Writes (plan → confirm) |
|---|---|---|
| Accounts and leeks | farmer, leeks, characteristics, capital, equipment, the worn loadout (capital inferred), saved loadouts | — |
| Re-optimisation | flagged leeks (level-ups, unlocks) and what the last re-optimisation found; the lab's planner played locally (fight types the leek plays, opponents near its level, its own AI) | its answer as a `loadout.apply` or `leek.capital` plan carrying the evidence (see [Re-optimisation](daily.md#re-optimisation)) |
| Loadouts | — | apply a build file (official loadout JSON or lab-loadout TOML/JSON) validated by lab-loadout's rules, with a restat potion when capital moves (`loadout/create` + `loadout/apply`); restat (`leek/use-potion`, admin potion first) |
| AI sync | compare the accounts' AI folder with a local tree; deployment health (folder, compile state, leeks on it) | `git/pull` on all accounts; assign an AI to a leek (`leek/set-ai`) |
| Inventory and market | every inventory list (weapons, chips, potions incl. admin restat potions, alteration items, components with their alterations, resources, schemes…), copies worn, market prices | buy with habs (`account` key) or crystals (session) |
| Forge | the server's preview (success and break odds) | alter a component: the plan carries the preview; refused above `[forge] max_break_percent` |
| Git (session) | `git/status` | `git/clone`, `git/checkout` |
| Fights | recent fights; harvest finished fights of the accounts into the fight corpus (`YYYY-MM.jsonl.zst` + `sets/mine.ids`) | — (local files only) |
| Sessions | session status | login, logout (opt-in per account) |
| Daily automation | fights left, registrations, garden opponents; routines (list, dry run, past runs); incremental fight harvest | garden fights (opponent chosen per fight, each fight generated before the next; shared out by behaviors), the habs fight pack, capital after level-ups, tournament and battle royale registrations; routines run them through plans and pre-approvals, once a day, from a systemd timer (see [Daily automation](daily.md)) |
| Fight reproduction | a fight as a test scenario (what is not expressible); compare two fights (winner, map, leeks, first differing action) | test leeks, scenario, maybe a test map, then `ai/test-scenario` (session; see [Fight reproduction](share.md)) |
