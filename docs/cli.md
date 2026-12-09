# Command line

`lw [--read-only] [--json] [--home DIR] <command>`. `--json` prints the core's values as JSON
(the same values the web app will receive). Commands that change an account print a plan and
the id to confirm.

| Command | What it does |
|---|---|
| `lw accounts [--refresh]` | accounts, key tier, session opt-in; with `--refresh`: farmer, habs, crystals, leeks |
| `lw leeks [--account A]…` | leeks of the accounts (default: every account with a key) |
| `lw loadout show --leek L --account A` | characteristics, capital, equipment, the worn loadout in lab-loadout's format |
| `lw loadout apply <build> --leek L --account A` | plan applying a build (official JSON or lab-loadout TOML/JSON) |
| `lw loadout restat --leek L --account A` | plan a restat (admin potion first; needs an `account` key or a session) |
| `lw loadout optimize --leek L --account A [--tier spend\|purchases\|restat\|forge] [--dry-run]` | re-optimise the leek with the lab's planner (fights in the types it plays, opponents near its level, its own AI as pilot) and plan what it finds: `loadout.apply` or `leek.capital` with the evidence (Elo ± interval per fight type, validated or not) in the risks; nothing better: a note on its flags (see [Re-optimisation](daily.md#re-optimisation)) |
| `lw loadout capital --leek L --account A --stat S` | plan spending the leek's unspent capital on one characteristic (`leek/spend-capital`, an `account` key) |
| `lw ai pull [--account A]… [--folder F] [--rebase]` | plan `git/pull` on the accounts |
| `lw ai status [--account A]… [--folder F] [--dir D]` | compare the accounts' files with the local tree |
| `lw ai assign <path> --leek L --account A` | plan giving a leek an AI |
| `lw inventory --account A [--equipped] [--lab]` | inventory (potions and alteration items included); `--lab` prints lab-loadout's inventory JSON |
| `lw market list --account A [--search S]` | prices and copies owned |
| `lw market buy <item> --account A [--quantity N] [--crystals]` | plan a purchase |
| `lw forge alter --component ID --alteration ID=N… --account A` | plan an alteration (with the server's preview) |
| `lw git clone <url> <folder> --account A` | plan a clone (session) |
| `lw git checkout <folder> <branch> --account A` | plan a checkout (session) |
| `lw git status <folder> --account A` | `git/status` (session) |
| `lw fights harvest [--account A]… [--dir D] [--limit N]` | add missing finished fights to the corpus, incrementally (a queue in the store keeps what is left for the next run) |
| `lw daily [--account A]…` | fights left (garden, team, battle royale), tournament / battle royale registrations, leeks flagged for re-optimisation (with what the last re-optimisation found) and today's loot |
| `lw garden opponents --account A (--leek L \| --farmer \| --composition C)` | the opponents the garden offers now |
| `lw garden fight --account A (--leek L \| --farmer \| --composition C) [--count N] [--policy P] [--pacing wait\|fast] [--through-level-ups]` | plan garden fights; each opponent is chosen when its fight starts (`weakest`, `suggested`, `strongest`, `random`, `predictor`, `batch`); `wait` (default) lets each fight be generated before the next and stops when a leek levels up |
| `lw garden bosses --account A [--leek L]… [--boss B]…` | the best set of leeks per boss and the estimated odds (reads only) |
| `lw garden boss --account A --boss B --leek L… [--count N] [--min-win P] [--pacing wait\|fast] [--through-level-ups]` | plan boss fights (one garden fight each), refused below the estimated odds asked (default 0.8) |
| `lw garden buy-fights --account A` | plan buying the 50-fight pack with habs and using it (an `account` key) |
| `lw tournament register\|unregister --account A [--leek L]… [--farmer] [--composition C]…` | plan tournament (un)registrations |
| `lw br register\|unregister --account A [--leek L]…` | plan automatic battle royale (un)registrations (session) |
| `lw routine list` | the config's routines, their problems and last runs |
| `lw routine run <name> [--dry-run] [--unattended] [--force]` | run a routine through plans: pre-approved plans run, the others wait (with `--unattended`: are not planned); once a day (see [Daily automation](daily.md)) |
| `lw routine runs [--routine R] [--limit N]` | reports of past runs |
| `lw routine install-timer <name> --at HH:MM [--dir D]` | write a systemd user timer running `lw routine run <name> --unattended` daily; prints the `systemctl --user enable --now` command (enables nothing) |
| `lw fight reproduce <fight\|record.json> --account A [--ai P] [--fallback-ai P] [--explicit-map] [--dry-run]` | plan an official test fight reproducing a fight (session for the test endpoints); `--dry-run`: the scenario, what is not expressible and the calls, no plan (see [Fight reproduction](share.md)) |
| `lw fight result <plan> [--wait S]` | the official link of a reproduction that ran, and its comparison with the source |
| `lw fight compare <a> <b>` | compare two fights (ids or record files): winner, map, leeks, first differing action |
| `lw plan list [--all]` / `show <id>` / `confirm <id>` / `discard <id>` | plans |
| `lw history [--limit N]` | the local log |
| `lw session login\|status\|logout --account A` | sessions |
| `lw serve [--port P] [--no-open] [--web-dir D]` | the local web app on 127.0.0.1 (see [Web app](web.md)); prints a one-time link and opens the browser |

Leeks are given by id or name; items by id or name (`potion_restat`).

```console
$ lw ai assign verdant/verdant.ls --leek MyLeek --account main
plan 3fa2c1d0 · ai.assign · pending
  1. Post leek/set-ai leek_id=12345 ai_path=verdant/verdant.ls [main · key]
     give leek MyLeek the AI `verdant/verdant.ls`
changes:
  leek MyLeek · AI: verdant/old.ls → verdant/verdant.ls
input hash: 9c1e…
confirm within 15 minutes: lw plan confirm 3fa2c1d0 (or discard it)
```
