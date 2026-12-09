# Daily automation

Garden fights, tournament and battle royale registrations, routines that run them every day
through plans and pre-approvals, and the incremental fight harvest. Everything that changes
an account is still a plan (see [Account write safety](safety.md)); routines only decide
*which* plans to make and run the ones a pre-approval covers.

## Facts

From the site's service list (`service/get-all`: module, function, method, scope,
parameters) and the official client. Scopes: a `player` key covers every garden and
tournament endpoint below; the automatic battle royale is **session-only**.

| What | Endpoint | Scope | Notes |
|---|---|---|---|
| Fights left | `GET garden/get` | player | `fights` (solo and farmer fights, shared), `max_fights`, per composition `fights`, `team_fights`, `battle_royale_fights`, `farmer_enabled`, `team_enabled`, `battle_royale_enabled`, `tournaments` (`farmer`, registered `compositions`, `leeks`) |
| Opponents | `GET garden/get-leek-opponents/<leek>`, `garden/get-farmer-opponents`, `garden/get-composition-opponents/<composition>` | player | about five candidates with level and talent (compositions: total level and power); a fight's target must be one of them, and the offer changes after every fight |
| Solo / farmer / team fight | `POST garden/start-solo-fight` (`leek_id`, `target_id`), `garden/start-farmer-fight` (`target_id`), `garden/start-team-fight` (`composition_id`, `target_id`) | player | answer `{fight}`; errors are `error_fight_*` codes, e.g. `already_has_fight_in_generation` (one fight is generated at a time) or `not_enough_fights` |
| Batches | `POST garden/start-{solo,farmer,team}-fight-batch` (`count`) | player | LW+ farmers only, by 5, 10 or 20; the site chooses the opponents |
| Leek tournament | `POST leek/register-tournament`, `leek/unregister-tournament` (`leek_id`) | player | state: `tournament.registered` of `leek/get-private/<leek>` |
| Farmer tournament | `POST farmer/register-tournament`, `farmer/unregister-tournament` | player | the farmer needs two leeks; state: `tournament.registered` of the farmer |
| Team tournament | `POST team/register-tournament`, `team/unregister-tournament` (`composition_id`) | player | state: `garden/get`'s `tournaments.compositions` |
| Automatic battle royale | `POST leek/register-auto-br`, `leek/unregister-auto-br` (`leek_id`) | **session** | level 20 or more, farmer with `br_enabled`; state: `auto_br` of `leek/get-private` |

Not used: `player/register-tournaments` (session; registers everything in one opaque call),
the challenges (`garden/start-*-challenge`, limited and seeded), boss fights, the live arena.

## Reads

```console
$ lw daily
main         fights 40/100 · team fights 2/10 · battle royale 10/10
             farmer tournament: yes
             leek MyLeek           L120 tournament: yes battle royale: yes
             team MyComposition    fights 2 · tournament: yes
$ lw garden opponents --account main --leek MyLeek
```

`Manager::daily_status` (one `farmer/get-from-token`, one `garden/get`, one
`leek/get-private` per leek) and `Manager::garden_opponents` back both, and the web app's
"Garden & tournaments" panels.

## Garden fights

`garden.fight` (`Request::GardenFight { account, target, count, policy }`): `target` is a leek
(solo), the farmer, or a composition (team). The plan has **one call per fight** whose
`target_id` is chosen **when the call is sent**, from the opponents offered then
(`ParamValue::Opponent`, shown `target_id=<opponent: weakest>`); the call's answer records the
opponent chosen. Planning checks the fights left (and refuses more than that), the leek or
composition, and that farmer or team fights are open; the plan's cost counts the fights, its
change is "garden fights: 40 → 30".

Opponent policies (`--policy`, `policy =`):

| Policy | Chooses |
|---|---|
| `weakest` (default) | lowest talent, then power, then level |
| `suggested` | the first opponent offered |
| `strongest` | highest talent |
| `predictor` | the best odds of the installed `OpponentPredictor` (e.g. a lab model); the weakest when it has no opinion; refused when none is installed |
| `batch` | the site's batch endpoints (LW+ only, multiples of 5): no opponent choice |

While the site generates the previous fight it answers `already_has_fight_in_generation`;
the call is retried every 2 seconds (15 times at most) before failing.

```sh
lw garden fight --account main --leek MyLeek --count 10 --policy weakest
lw garden fight --account main --farmer --count 5
lw garden fight --account main --composition 123 --count 2
```

## Registrations

`tournament.register` / `tournament.unregister` take entrants (leeks, the farmer,
compositions) and make one call per entrant not yet in the wanted state; a plan with nothing
to do sends nothing. `br.register` / `br.unregister` take leeks (session, level 20 or more).

```sh
lw tournament register --account main --leek MyLeek --farmer --composition 123
lw br register --account main            # every leek of level 20 or more
```

## Routines

A routine is a named list of steps in the config. `lw routine run <name>` expands each step
into requests (one per account, leek or composition) and plans each one:

- a plan with nothing to send is "nothing to do";
- a plan a `[[preapproved]]` entry covers is **confirmed at once** (it is still computed,
  stored, hash-checked and logged);
- any other plan **stays pending** for `lw plan confirm` (or the Plans page) and expires after
  15 minutes; with `--unattended` it is not even planned, only reported as "needs approval";
- `--dry-run` (and any read-only manager) plans nothing for real: the report says what would
  run and what would need approval.

A routine runs **once a day** (the day of `[daily] timezone`, default `Europe/Paris`, when the
game's day starts). The store records what each item did; a second run the same day skips
what ran, starts only the garden fights still missing (`fights = 5` per leek means 5 for the
day, not 5 more), and reuses a plan still pending instead of making another. `--force`
ignores the record. Two runs of the same routine cannot overlap (a lock in the store). The
summary lists every item (ran, failed, to confirm, would run, needs approval, nothing to do,
done today, refused, errors), the garden fights started and the fights harvested; it is
stored (`lw routine runs`) and `lw routine run` exits with an error when something failed.

```toml
[daily]
timezone = "Europe/Paris"

[[routine]]
name = "daily"
description = "garden, registrations, harvest"
steps = [
    # All remaining garden fights, shared by every leek, two kept for playing by hand.
    { action = "garden.fight", accounts = ["*"], fights = "all", keep = 2, policy = "weakest" },
    { action = "garden.fight", accounts = ["main"], target = "team", fights = "all" },
    { action = "tournament.register", accounts = ["*"] },
    { action = "br.register", accounts = ["main"] },
    { action = "fights.harvest" },
]
```

| Step option | Actions | Meaning |
|---|---|---|
| `action` | all | `garden.fight`, `tournament.register`, `tournament.unregister`, `br.register`, `br.unregister`, `ai.pull`, `fights.harvest` |
| `name` | all | label in the summary |
| `accounts` | all | account names; `"*"` or none: every account with a key |
| `leeks` | garden (solo), tournament, br | leek ids or names; `"*"` or none: every leek |
| `target` | garden | `solo` (default), `farmer`, `team` |
| `fights` | garden | a number per leek (solo), per account (farmer) or per composition (team), or `"all"` remaining (shared evenly by the leeks for solo); default `"all"` |
| `keep` | garden | fights each account keeps (solo and farmer) |
| `policy` | garden | opponent policy (default `weakest`; `batch` rounds down to multiples of 5) |
| `entrants` | tournament | `leeks`, `farmer`, `teams` (default all three; a composition shared by several accounts is registered once) |
| `folder`, `rebase` | ai.pull | folder (default `[workspace] ai_folder`) |
| `limit` | fights.harvest | fights fetched at most (default all) |

Options that do not apply to a step's action, unknown actions, policies or targets are
reported by `lw routine list` and the routine does not run until they are fixed.

### Pre-approvals for routines

What runs unattended is exactly what the `[[preapproved]]` entries cover (same action, every
account and leek in scope, costs within limits, daily counts). Garden fights need
`max_fights`: the fights one account may start in 24 hours under the entry (this plan's
included), counted from the plans run; without it, as with habs, crystals and potions, the
entry covers no fight. `max_per_day` counts plan executions of the action across every
account (one plan per leek and day for solo fights), so leave it out or size it accordingly.

```toml
[[preapproved]]
name = "daily garden"
action = "garden.fight"
accounts = ["*"]
max_fights = 100          # per account and 24 hours

[[preapproved]]
name = "tournaments"
action = "tournament.register"
accounts = ["*"]

[[preapproved]]
name = "battle royale"
action = "br.register"
accounts = ["main"]       # needs the account's session
```

Registrations spend nothing; unregistrations are deliberately left to the user (no entry
above covers them).

## Scheduling

No daemon: the system runs `lw` once a day. `lw routine install-timer daily --at 08:00`
writes a systemd **user** service and timer (in `~/.config/systemd/user/`, or `--dir`) and
prints how to enable them; it enables nothing itself.

```console
$ lw routine install-timer daily --at 08:00
wrote ~/.config/systemd/user/lw-routine-daily.service
wrote ~/.config/systemd/user/lw-routine-daily.timer
the timer is not enabled; to enable it:
  systemctl --user daemon-reload && systemctl --user enable --now lw-routine-daily.timer
```

- The units run the `lw` binary that wrote them: install it first
  (`cargo install --path crates/manager-cli`) rather than writing them from a `target/` build.
- The service runs `lw routine run daily --unattended` (with `LW_MANAGER_HOME` when `--home`
  was given): only pre-approved plans are made; the rest shows as "needs approval" in the
  summary, in `journalctl --user -u lw-routine-daily.service` and in `lw routine runs`.
- The timer fires at the machine's local time (`OnCalendar=*-*-* 08:00:00`), with up to two
  minutes of random delay; `Persistent=true` runs a missed day at the next login.
- Session-only steps (`br.register`) need the keyring unlocked in the user session; without a
  session they are refused and reported.
- Run `lw routine run daily --dry-run` first, and check `systemctl --user list-timers`.
  `systemctl --user disable --now lw-routine-daily.timer` stops it.

## Fight harvest

`lw fights harvest` (and the `fights.harvest` step) reads every account's farmer and leek
histories (about the last thousand fights each), and **queues** in the local store every
finished fight missing from the corpus. Each run fetches the queue (all of it by default,
`--limit N` at most) and writes it into the corpus (`YYYY-MM.jsonl.zst`, `sets/mine.ids`) in
chunks of 500, so an interrupted run keeps what it fetched; what is left, or failed, stays
queued for the next run even after it has left the site's history window (a fight that fails
five times is given up). The report gives the fights found per account, the last harvest, the
fights queued by earlier runs, added, left and failed. Read-only runs and dry runs only
count.
