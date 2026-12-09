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
| A started fight | `GET fight/get/<fight>` | base | `status` 0 while it waits or is generated, 1 or more once done (`winner`); the official client polls it every 1 s, then 0.5 s more each time up to 4 s. The opponents offered change once it is generated |
| Fight pack for habs | `POST market/buy-habs-quantity` (`item_id=50fights`, `quantity=1`) | account | the "no more fights" dialog: needs the farmer's `buy_fights_enabled`, refused while `habs_fights` (already bought) is set; the client shows the price `round(10 000 + ((total_level − 1) / 1203)^1.5 × 4 990 000)` habs; the pack (template 265, 50 fights) lands in `fight_packs` |
| Use a fight pack | `POST item/retrieve` (`template`, `quantity`) | account | answers the `fights` added |
| Spend capital | `POST leek/spend-capital` (`leek_id`, `characteristics` JSON of points per characteristic) | account | the leek's `capital` is what is left to spend |
| Leek tournament | `POST leek/register-tournament`, `leek/unregister-tournament` (`leek_id`) | player | state: `tournament.registered` of `leek/get-private/<leek>` |
| Farmer tournament | `POST farmer/register-tournament`, `farmer/unregister-tournament` | player | the farmer needs two leeks; state: `tournament.registered` of the farmer |
| Team tournament | `POST team/register-tournament`, `team/unregister-tournament` (`composition_id`) | player | state: `garden/get`'s `tournaments.compositions` |
| Automatic battle royale | `POST leek/register-auto-br`, `leek/unregister-auto-br` (`leek_id`) | **session** | level 20 or more, farmer with `br_enabled`; state: `auto_br` of `leek/get-private` |
| Garden battle royale | websocket (`ARENA_REGISTER`…) | session | 10 to 20 players; **costs one garden fight** when it starts (the official client takes it from `garden.fights`); the automatic one (every two hours, 9:15 to 23:15) does not seem to |
| Bosses | `GET boss/get-all` | base | `id`, `name`, `level`: Nasu Samurai (1, L100), Fennel King (2, L200), Evil Pumpkin (3, L300), Fennel & Pumpkin (1023, L300, event) |
| Boss fight | `POST garden/start-boss-fight` (`boss_id`, `participants`: JSON array of the account's leek ids) | player | **one garden fight** per farmer, whatever the number of leeks (at most 8 in a squad); no boss counter, cooldown or level requirement found; the answer may not name the fight (it is then the newest boss fight of the farmer's `fight_history`); squads with other farmers are websocket-only; `-batch` (`count`) is LW+ only |
| A fight's rewards | `GET fight/get/<fight>` | base | `report.leeks1`/`leeks2` (`report.leeks` in a battle royale): each leek's `level` after the fight, `xp`, `cur_xp`, `prev_xp`, `next_xp`, `money` (habs) and `resources` (dropped items, template → quantity) |
| Inventory | `farmer/get-from-token` | player | free copies of `weapons`, `chips`, `components`, `resources`, `schemes`, `potions`…; worn copies only in each leek's `leek/get-private` |

No loot table is published. Drops seen in boss fights: Nasu (flower, wrench, eggplant flesh,
topaz, leek leaf, iron chest, a potion, habs boxes), Fennel King (sliced fennel), Fennel &
Pumpkin (pumpkin seeds, sliced fennel, lantern).

Not used: `player/register-tournaments` (session; registers everything in one opaque call),
the challenges (`garden/start-*-challenge`, limited and seeded), boss squads with other
farmers (websocket), the live arena.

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
"Garden & tournaments" panels. `lw daily` also lists the leeks flagged for re-optimisation
and today's loot:

```console
             re-optimise MyLeek           level 120 → 121 (lw loadout optimize --account main --leek 11)
             re-optimise MyLeek           new item weapon_magnum (lw loadout optimize --account main --leek 11)
                         examined: no change beats the worn build; 3840 fights in 95 s; …
             loot today: weapon_magnum +1 · flower +6
             of which fight drops: flower +6
```

## Garden fights

`garden.fight` (`Request::GardenFight { account, target, count, policy, pacing }`): `target` is a leek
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
| `random` | any offered opponent, at random |
| `predictor` | the best odds of the installed `OpponentPredictor` (e.g. a lab model); the weakest when it has no opinion; refused when none is installed |
| `batch` | the site's batch endpoints (LW+ only, multiples of 5): no opponent choice |

**Pacing** (`--pacing`, `pacing =`): with `wait` (the default) each fight's status is read
(`fight/get`, like the official client) until it is generated before the next fight starts:
its result is known, the leeks' levels are up to date (level-ups, capital), and the next
opponent is chosen from the new offer. With `fast` the next fight starts at once; the site
still generates one fight at a time and refuses a start meanwhile. Either way:

- every start reads the opponents just before it;
- `already_has_fight_in_generation` (the previous fight is still generated): the start is
  retried every 2 seconds, 15 times at most, with the opponents read again each time;
- `target_not_in_garden` (the opponent left the offer since it was read; the refusal costs
  no fight): the opponents are read again and the fight is retried, 3 times at most;
- a fight still refused for its opponent (or for the busy site) is reported (`N. failed: …`)
  and the **next fights still run**; any other error (`not_enough_fights`, a credential…)
  stops the rest of the plan. The plan ends `failed` if any fight failed; a routine reports
  "x of y fights started" and starts the missing ones at its next run of the day.

**Stop on level-up** (`--through-level-ups` to turn it off; `stop_on_level_up = false` in a
step): with `wait` pacing, each generated fight's report gives the levels of the account's
leeks in it (the farmer is read when there is no report). When one went up:

- its re-optimisation flag is raised in the store (`leek_needs_reopt`: account, leek, from,
  to, time; a second level-up before the build is optimised again widens the open flag);
- the plan **stops**: its remaining fights are not started, and the plan still ends
  `executed` (the outcome's `stopped` says why: `MyLeek 120 → 121: fights stopped`);
- in a routine, the rest of the run starts no more fights for that leek (its solo fights,
  the farmer fights, the boss fights it would take part in); the next run of the day fights
  again (the flag stays for `loadout.optimize`). Team fights are only stopped inside their
  own plan (the compositions' leeks are not known before a fight).

`fast` pacing and batches do not read the fights: no stop, no per-fight loot.

A live run of two solo fights hit `HTTP 409 error_fight_target_not_in_garden` on the second:
it was aimed at an opponent read while the first fight was still being generated, and the
offer had changed by the time the start was accepted. The mock site of the tests reproduces
this (the offer rotates once a fight is generated, a stale target gets 409).

```sh
lw garden fight --account main --leek MyLeek --count 10 --policy weakest
lw garden fight --account main --farmer --count 5 --pacing fast
lw garden fight --account main --composition 123 --count 2
lw garden buy-fights --account main          # the 50-fight pack for habs (a plan)
lw loadout capital --account main --leek MyLeek --stat life
```

## Boss fights

`garden.boss` (`Request::GardenBoss { account, boss, participants, count, min_win, pacing,
stop_on_level_up }`, `lw garden boss`) starts `count` fights of the account's leeks against a
boss, one `garden/start-boss-fight` call each (one garden fight each). Planning checks the
leeks (1 to 8, the account's), the fights left, and **estimates the odds**: below `min_win`
(per mille in the request; `--min-win 0.8` on the command line, the default) the plan is
refused, and the estimate is in the plan's risks ("estimated 92.0 % to win each fight
(history: 11 wins by sides at most as strong, 0 losses by sides at least as strong)").

`lw garden bosses --account A` shows, for each boss, the best set of the account's leeks and
its odds (reads only):

```console
$ lw garden bosses --account main
main · 40 garden fights left (a boss fight costs one) · 12 recorded boss fights as evidence
  nasu_samurai     L100   92 % with MyLeek (L301), Other (L250) (history: 11 wins by sides at most as strong, 0 losses by sides at least as strong)
  fennel_king      L200   33 % with MyLeek (L301), Other (L250) (history: 0 wins by sides at most as strong, 1 loss by sides at least as strong)
```

### The odds: a heuristic, and a plug-in point

A boss fight **cannot be simulated exactly**: the mobs' AIs and items are the server's
(the engine replays recorded boss fights exactly, fixed maps included, but cannot play a new
one; the old monorepo's rebuilt mob AIs agree with the real mobs on about a third of their
choices). So:

- a **`BossPredictor`** can be installed (`ManagerBuilder::boss_predictor`), e.g. a lab
  simulation with mob AIs; its probability is used when it gives one;
- otherwise the built-in **history estimate**: among the account's recorded boss fights
  against that boss (the fight corpus of `[workspace] fights_dir`, fights the account's
  farmer took part in, and the boss fights the manager ran), the **wins of sides at most as
  strong** as the proposed one and the **losses of sides at least as strong** count
  ("as strong": no more leeks, and, levels sorted from the highest, each level at most the
  other's); P = (wins + 1) / (wins + losses + 2). Without evidence it is 50 %: it takes
  three such wins without a loss to reach 80 %. Levels stand for strength (the account's
  builds and AI are assumed), which is why other farmers' fights do not count.

So the first boss fights of an account are started by hand (`lw garden boss … --min-win 0`,
a plan to confirm, its risk says 50 %); from three wins on, a routine step can take over.
The heuristic is not validated on real fights: the private corpus holds four real boss
fights, none of the accounts' (the estimate abstains at 50 % on each), which is not enough
to measure an accuracy.

**Choice**: for each boss (all, or `bosses`), the participant set (non-empty subsets of the
selected leeks, the 8 strongest at most) with the best odds, more leeks on ties (they all
gain experience); then, among the bosses whose odds reach `min_win`, the best **expected
value** = odds × the boss's level in hundreds (no loot table is published; the deeper bosses
drop the rarer resources).

```toml
[[preapproved]]
name = "bosses"
action = "garden.boss"
accounts = ["main"]
max_fights = 5            # garden fights, boss fights included

[[routine]]
name = "daily"
steps = [
    # One boss fight per account and day (the best one it expects to win, at 85 % or more).
    { action = "garden.boss", accounts = ["main"], min_win = 0.85 },
]
```

`garden.boss` step options: `fights` (boss fights per account and day, default 1; `"all"`:
every garden fight left), `keep`, `leeks` (the candidates), `bosses` (by id or name),
`min_win` (a fraction or a percentage, default 0.8), `pacing`, `stop_on_level_up`. A step
with no boss reaching `min_win` is "nothing to do" and says the estimates. Pre-approvals of
`garden.fight` and `garden.boss` count each other's fights against `max_fights` (one counter
on the site).

## Loot and re-optimisation

Fights bring items (resources, sometimes equipment or potions), which can make a new weapon,
chip or component usable, or a craft possible. For every executed garden or boss fight plan
the manager:

1. reads the account's **possessions** before and after (`farmer/get-from-token`: free
   copies of every list; each leek's `leek/get-private`: worn copies) and records the
   difference (`account_loot`, source `plan:<id>`); with `wait` pacing, each fight's report
   drops too (source `fight:<id>`);
2. looks for **unlocks**: an equipment template the account did not have, or a craft
   (game data `schemes`, the scheme item owned, ingredients recursively crafted up to three
   levels, the scheme not consumed) that was not possible before and is now, of an item the
   account does not have;
3. **flags** the leeks of a high enough level for it (reason `new item X`, `craft of X now
   possible`), like a level-up.

The outcome (and `lw plan confirm`) prints the loot and the unlocks; a routine's report adds
them up with the level-ups; `lw daily` and the web app show today's loot and the flags.

`loadout.optimize` (a routine step: `accounts`, `leeks`) re-optimises the flagged leeks with
the lab's per-leek planner (`lab-loadout::reoptimize`, feature `lab`; `lw` and `lw serve`
install it, `ManagerBuilder::lab_optimizer`); `lw loadout optimize` and the web app's
"Optimise" button do it for one leek, flagged or not. See [Re-optimisation](#re-optimisation).

```toml
steps = [
    { action = "garden.fight", accounts = ["*"], behavior = "equalize", team = true },
    { action = "loadout.optimize", accounts = ["*"] },
]
```

(`loadout.optimize` decides where the new capital goes from fights; a `leek.capital` step
before it would spend it on a fixed characteristic first.)

## Re-optimisation

```sh
lw loadout optimize --account main --leek MyLeek              # a plan to confirm
lw loadout optimize --account main --leek MyLeek --dry-run    # the plan, not stored
lw loadout optimize --account main --leek MyLeek --tier restat
```

**What the planner gets** (`ReoptContext`, read from the account):

- the leek as worn (`leek/get-private`: its build is imported with the capital inferred,
  the new capital unspent), the account's **free stock** (`farmer/get-from-token`: every
  inventory list, potions included), habs and crystals, and its **other leeks as worn**
  (their items are not free);
- the **fight types it plays**: solo always; farmer when the account has several leeks and
  farmer fights (`garden/get`), its side being the account's leeks; team for each composition
  of the farmer's team that holds it (`team/get/<team>`), its side being the composition
  (team mates of other farmers from `leek/get`). Every type weighs the same;
- the **pilot**: the AI the leek runs, every file of its folder read from the account
  (`ai/get-farmer-tree`, `ai/read-many`), else the local `[workspace] ai_dir` when the AI is
  in `ai_folder`. The pilot drives both sides of every fight (the lab's model);
- the **opponents** near its level: the suites of the lab's ledger (the user-level PostgreSQL
  cluster, `$LEEKWARS_LAB_DB` or `[optimize] ledger`; the manager never starts it), else the
  suite files of the private corpus (`[optimize] suites_dir`, by default `suites/` of
  `$LEEKWARS_PRIVATE` or two levels above `[workspace] fights_dir`) resolved locally. Solo: the
  builds within `level_gap` levels (the window doubles until there are 8), nearest first, at
  most `max_opponents`; farmer and team: the suites' real compositions whose mean level is
  near the side's, else sides made of near-level builds (said in a note). Without any pool
  the candidates are screened against the leek's own build and the account's leeks only,
  never validated, with a note saying why.

**What it does**: `reoptimize_leek` lists the candidates of the tier (default `spend`: the
unspent capital on each characteristic, with the worn items or with weapons and chips
re-picked among the owned free ones; `purchases`, `restat` and `forge` add costlier ones),
plays each against the worn build in every fight type (`screening_pairs`), then the best of
each tier again on fresh seeds (`validation_pairs`, a sequential test). The recommended
proposal is the best **validated** one of the cheapest tier (stronger in some type, weaker in
none). Fights run on this machine (`mode`, `threads`) and are cancelled after `timeout`
seconds (the step then reports it and keeps the flags).

**What becomes of it**:

| Answer | Plan | Flags |
|---|---|---|
| only the unspent capital moves, to one characteristic | `leek.capital` with the evidence | cleared when it executes |
| a build (items re-picked, a restat) | `loadout.apply` (the build in lab-loadout TOML) with the evidence | cleared when it executes |
| purchases first, or a forge plan | none: the step is refused with what to buy (`lw market buy`, `lw forge`) | kept |
| nothing beats the worn build | none | kept, with a note (`examined: …`) |

The **evidence** (`Request::{LoadoutApply, LeekCapital}::evidence`) is shown in the plan's
risks: `validated` (info) or `unvalidated` (caution: screening only, or a validation that did
not confirm it), then one `elo` line per fight type (`solo: +42 Elo [+12, +72] over 64 pairs
(validation, stronger)`), the number of simulated fights, their time and the opponents'
origin. A routine does not play a leek again while every open flag carries a note; a new
level-up (it widens the flag and removes its note) or a new unlock does. `lw daily` and the web
app show the notes.

```toml
[optimize]
screening_pairs = 24       # observations per candidate and fight type
validation_pairs = 200     # at most, per fight type, on fresh seeds; 0: screening only
allow_purchases = false    # tiers the routine may propose (`--tier` overrides them)
habs_cap = 200000          # at most this many habs for a purchase proposal
allow_restat = false
allow_forge = false
timeout = 900              # seconds per leek
threads = 0                # fight workers (0: every CPU)
mode = "jit"               # interpreter | jit | plugin (native plugins in the lab's cache)
pools = "auto"             # auto (ledger, else suite files) | ledger | corpus | none
# ledger = "host=… dbname=leekwars"
# suites_dir = "/path/to/leekwars-private/suites"
level_gap = 10
max_opponents = 40
```

## Fight packs

`garden.buy_fights` (`Request::GardenBuyFights { account }`, `lw garden buy-fights`) buys the
50-fight pack with habs and uses it: two calls, `market/buy-habs-quantity`
(`item_id=50fights`) then `item/retrieve` (template 265). Planning reads the farmer: nothing
to do when the pack is already bought (`habs_fights`), refused when the site sells it no
fights (`buy_fights_enabled`) or the habs are short. The plan's cost is the price the official
client shows (from the farmer's total level; the site charges its own), so a pre-approval
needs `max_habs`. Both endpoints need an `account` key. Crystal packs (session only) and
packs already owned are left to the site.

## Capital

`leek.capital` (`Request::LeekCapital { account, leek, stat }`, `lw loadout capital`) spends a
leek's unspent capital on one characteristic: the points it buys from the leek's current
value (the site's price tiers, e.g. life 4 points per capital up to 1000 bought, then 3), in
one `leek/spend-capital` call (an `account` key). Nothing to do when the capital buys
nothing. As a routine step after the garden fights (with `pacing = "wait"` the levels are up
to date), it spends what level-ups brought:

```toml
{ action = "leek.capital", accounts = ["main"], leeks = ["MyLeek"], stat = "life" }
```

To follow a build instead, apply it (`lw loadout apply`, `loadout.apply`): its capital
allocation is the target.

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
done today, refused, errors), the garden fights started and the fights harvested, then the
level-ups, the loot and the unlocks of the plans that ran; it is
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
| `action` | all | `garden.fight`, `garden.boss`, `loadout.optimize`, `garden.buy_fights`, `leek.capital`, `tournament.register`, `tournament.unregister`, `br.register`, `br.unregister`, `ai.pull`, `fights.harvest` |
| `name` | all | label in the summary |
| `accounts` | all | account names; `"*"` or none: every account with a key |
| `leeks` | garden (solo, behaviors), garden.boss (candidates), loadout.optimize, leek.capital, tournament, br | leek ids or names; `"*"` or none: every leek |
| `target` | garden | `solo` (default), `farmer`, `team` |
| `behavior` | garden | instead of `target`: how the solo and farmer fights are shared out (see [Fight kinds](#fight-kinds)) |
| `weights` | garden (`solo_balanced`, `balanced`, `equalize`) | relative shares by leek name or id and `farmer` (default 1 each) |
| `todo` | garden (`todolist`) | fights per day by leek name or id and `farmer` |
| `fights` | garden, garden.boss | boss: fights per account and day (default 1); with `target`: a number per leek (solo), per account (farmer) or per composition (team), or `"all"` remaining (shared evenly by the leeks for solo); with `behavior`: the account's total; default `"all"` |
| `keep` | garden, garden.boss | fights each account keeps (solo and farmer) |
| `keep_for` | garden | garden fights left for the battle royale and boss fights, on top of `keep`: `{ br = 1, boss = 3 }` (both cost a garden fight) |
| `team` | garden | also start the team fights of the account's compositions (with a `behavior` or a solo / farmer `target`) |
| `team_keep` | garden | team fights each composition keeps (with `team = true` or `target = "team"`) |
| `team_share` | garden | the part of each composition's team fights of the day to start: a count (`3`), a fraction (`0.5`) or a percentage (`"50%"`); default all (with `team = true` or `target = "team"` without `fights`) |
| `policy` | garden | opponent policy (default `weakest`; `batch` rounds down to multiples of 5) |
| `pacing` | garden, garden.boss | `wait` (default) or `fast` (not with `batch`) |
| `stop_on_level_up` | garden, garden.boss | with `wait`: stop a leek's fights when it levels up (default true) |
| `bosses` | garden.boss | boss ids or names (default: every boss) |
| `min_win` | garden.boss | lowest estimated probability of winning (default 0.8) |
| `stat` | leek.capital | the characteristic the capital goes to (`life`, `strength`, …) |
| `entrants` | tournament | `leeks`, `farmer`, `teams` (default all three; a composition shared by several accounts is registered once) |
| `folder`, `rebase` | ai.pull | folder (default `[workspace] ai_folder`) |
| `limit` | fights.harvest | fights fetched at most (default all) |

Options that do not apply to a step's action, unknown actions, policies, behaviors, pacings,
characteristics or targets, and contradictions (`behavior` with `target`, `weights` for a
behavior without shares, `todolist` without `todo`, `solo` without `leeks`, `team_keep`
without team fights…) are reported by `lw routine list` and the routine does not run until
they are fixed. A `weights` or `todo` name that matches no leek of the step's accounts is an
error of the step at run time (the other items still run).

### Fight kinds

A garden step either names a `target` (the options above, unchanged) or a **`behavior`** that
shares out each account's solo and farmer fights (the site counts them together), after
`keep`:

| Behavior | Gives |
|---|---|
| `solo` | every fight to one leek: the first of `leeks` the account has |
| `farmer` | every fight to the farmer |
| `solo_balanced` | shared by the selected leeks, by `weights` (default 1 each) |
| `balanced` | shared by the leeks and the farmer, by `weights` (`farmer` too); without farmer fights open, by the leeks only |
| `equalize` | to the leeks below the highest selected level, in proportion to their gap (the lowest first); **level-locked leeks** (level 301, or experience blocked: `xp_blocked`) get no catch-up fights; once the leeks that can level are equal — or when every leek is locked — as `balanced` |
| `todolist` | the counts of `todo` (per day, topped up like `fights = N`), leeks in id order then the farmer, within the fights left |

Shares are split by largest remainders (10 fights at 2:1:1 give 5, 3, 2). `keep` and
`keep_for` come off the budget first; `team_share` takes a part of each composition's team
fights of the day (those left plus those the step started today, so a second run tops up to
the same part), `team_keep` still kept. With a behavior,
`fights = N` is the account's total for the day (`"all"`, the default, is every fight left).
`team = true` adds the team fights of the account's compositions, `team_keep` kept per
composition. Distributions are computed when the routine runs, from the site's levels and
fights left: `equalize` follows the levels from day to day, but one day's fights may take a
leek past the others when the gap is small for its level.

```toml
[[routine]]
name = "daily"
steps = [
    # Leeks and farmer 1:1:2, two fights kept; then every team fight; one fight generated at a time.
    { action = "garden.fight", accounts = ["main"], behavior = "balanced",
      weights = { farmer = 2 }, keep = 2, team = true, team_keep = 0, pacing = "wait" },
    # The second account levels its youngest leek first.
    { action = "garden.fight", accounts = ["alt"], behavior = "equalize", policy = "random" },
    # Exact counts for a third one.
    { action = "garden.fight", accounts = ["third"], behavior = "todolist",
      todo = { farmer = 20, "MyLeek" = 30 } },
    { action = "leek.capital", accounts = ["*"], stat = "life" },
]
```

A routine like the owner's — equalize, team fights at half, a fight kept for a boss, the
boss fight it expects to win, then re-optimisation:

```toml
[[routine]]
name = "daily"
steps = [
    { action = "garden.fight", accounts = ["*"], behavior = "equalize",
      keep_for = { boss = 1 }, team = true, team_share = "50%" },
    { action = "garden.boss", accounts = ["*"], min_win = 0.85 },
    { action = "loadout.optimize", accounts = ["*"] },
]
```

`lw routine run daily --dry-run` (and the web app's preview) shows each account's
distribution before anything runs:

```console
1. 1 garden.fight
   main · balanced · 40 fights left, 2 kept: solo MyLeek (L120) 10 · solo Other (L95) 9 · farmer Me 19 · team MyTeam 3
   [would run] Start 10 solo garden fights · main · plan dry-1a2b3c4d · pre-approved by `daily garden`
   …
2. 2 garden.fight
   alt · equalize · 100 fights left: solo Elder (L98) 0 · solo Young (L40) 100 · farmer Alt 0 (levels Elder L98, Young L40: the lowest first, until level 98)
```

With the owner-like routine above (reserves and a team share):

```console
1. 1 garden.fight
   main · equalize · 100 fights left, 1 reserved: solo Elder (L98) 0 · solo Young (L40) 99 · team MyTeam 5 (levels Elder L98, Young L40: the lowest first, until level 98; reserved: boss 1; team MyTeam: 50% of 10)
```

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
above covers them). A fight pack spends habs: its entry needs `max_habs` (the price grows
with the farmer's total level, up to 5 000 000). Spending capital costs no currency, so an
entry for `leek.capital` covers it as is (restrict it with `leeks`).

```toml
[[preapproved]]
name = "fight pack"
action = "garden.buy_fights"
accounts = ["main"]
max_habs = 400000         # per purchase

[[preapproved]]
name = "capital"
action = "leek.capital"
accounts = ["main"]
```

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
