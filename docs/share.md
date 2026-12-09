# Fight reproduction

Implements the umbrella's [fight sharing](https://nyalephthecat.github.io/leekwars-dev/design/fight-sharing.html)
design (D-019) in `manager-core` (`features::share`): a fight — one of the site's, or a record
of our generator in the `fight/get` format — becomes an official **test fight** on
leekwars.com with the same leeks, builds, AIs, seed and fight type. The test fight has a
public link that can be shared, and its log is compared with the source.

## How a fight becomes a test scenario

Facts from the site's service list and the official client's editor test dialog.

| Fight record | Test scenario | Endpoint (scope) |
|---|---|---|
| each leek of `data.leeks` (summons excluded: the fight creates them), in fight-entity order | a **test leek** with the characteristics it fought with (components folded in: test leeks have none), its level, weapons and chips (item ids, in the record's order); named as in the fight | `test-leek/new {name}` → `id`, `test-leek/update {id, data}` (session) |
| fight type (solo, farmer, team, battle royale) | scenario `type` (0, 1, 2, 3) | `test-scenario/new {name}` → `id`, `test-scenario/update {id, data}` (session) |
| `seed` | scenario `seed` (1 … 2³¹−1) | in the same `data` |
| `data.map` | **by default none**: the seed regenerates the fight's random map (obstacles and starting cells). Fixed maps, or `--explicit-map`, use a **test map**: obstacles (size 1 → `1`, 2×2 → `2` on the anchor cell) and each team's starting cells in entity order | `test-map/new {name}` → `id`, `test-map/update {id, data}` (session); the map id goes into the scenario's `data` |
| sides 1 and 2 (battle royale: everyone on side 1) | `team` 0 or 1 | `test-scenario/add-leek {scenario_id, leek, team, ai}` (session) |
| — | the AI of each leek: `--ai` for all; else the leek's **current** AI when it belongs to one of the managed accounts and that file exists on the running account; else `--fallback-ai` | in `add-leek` |
| — | the run: answers the test fight's id | `ai/test-scenario {scenario_id, ai_id}` (`player` key) |

Ids returned by a call are referenced by the later calls of the plan (`<call 1 /id>`), and
the test map's id is put into the scenario's JSON data at execution
(`ParamValue::Json`).

### Exact or approximate

The official generator seeds its random generator with the fight's seed; the map, the
starting cells, the play order and every random event follow from it and from the entities
(order, characteristics, equipment) and their AIs. So the reproduction is **exact** when the
site regenerates the same map from the seed and the AIs behave the same. Known differences,
listed with every plan:

- **AIs**: a fight record does not say which AI a leek fought with: the leek's current AI is
  used (or the one given). Other farmers' AIs are private: their leeks need `--ai` or
  `--fallback-ai`, which makes the reproduction a re-enactment rather than a replay.
- **Identity**: test leeks belong to the account: AIs see other leek and farmer ids and names,
  no registers, and the `test` fight context.
- **Components** are folded into the characteristics.
- **Explicit maps** (fixed maps, `--explicit-map`) give exact obstacles and cells, but the
  generator then skips the random map generation, so later random events differ from the
  source.
- **Levels**: the record's level is sent; if the site recomputes a test leek's level, summons'
  characteristics (which depend on it) may differ.

### Not shareable

Reported (as *blocking* issues) instead of approximated: boss, war, chest-hunt and colossus
fights; turrets, chests, mobs; more leeks than the scenario type takes (1 per side in solo, 4
in farmer, 6 in team, 10 in battle royale); more than two sides outside battle royales; a seed
outside 1 … 2³¹−1; characteristics outside the test leeks' limits (life 1–100 000,
characteristics 0–9 999, frequency 100–9 999, TP 0–1 000, MP 0–100, cores 1–30, RAM 1–40,
level 1–301); more than 4 weapons; a leek without a known AI; an AI path that is not a file of
the account; an unfinished fight.

## Plan → confirm → result

A reproduction is an account write (`fight.reproduce`): it creates test leeks, a test scenario
and maybe a test map **on the account** (they stay there; delete them in the site's editor),
and runs one test fight. It follows [account write safety](safety.md):

1. `lw fight reproduce <fight-id|record.json> --account A [--ai P] [--fallback-ai P]
   [--explicit-map] [--dry-run]` — `--dry-run` only shows the reproduction (the scenario, the
   issues, the calls and the credentials missing) and stores nothing; without it the plan is
   stored as pending (a dry run with `--read-only`). Planning is refused when the fight is not
   shareable or a credential is missing (the test endpoints need a logged-in session).
2. `lw plan confirm <plan>` recomputes it (the fight, the leeks' current AIs, the account's AI
   files are hashed) and sends the calls in order.
3. `lw fight result <plan> [--wait S]` reads the test fight id the last call answered, waits
   for the site to finish it, and prints the **official link** and the comparison with the
   source.

`lw fight compare <a> <b>` compares any two fights (ids or record files): winner, map
(obstacles, starting cells), leeks (team, level, characteristics, weapons, chips by entity
id), the number of identical leading actions and the first differing action with its turn.

The web app's **Fights** page has a **Reproduce** button on every finished fight (the plan
opens in the plan overlay), the options (AI for unknown leeks, explicit map), and the
reproductions that ran with their official link and comparison
(`GET /api/reproductions/{plan}?wait=`).

## Example

```console
$ lw fight reproduce 12345678 --account main --fallback-ai verdant/verdant.ls --dry-run
fight 12345678 · solo · garden · seed 123456789 · winner 1 · 13 turns · 549 actions
on `main`: solo test scenario, seed 123456789, map seed (68 obstacles)
test leeks:
  Rival (entity 0, team 1 → 1) level 301 · life 2965 … · 4 weapons, 23 chips
     AI verdant/verdant.ls (fallback)
  MyLeek (entity 1, team 2 → 2) level 301 · life 2690 … · 4 weapons, 22 chips
     AI verdant/verdant.ls (the leek's current AI) · leek of account main
approximations:
  - context: the test fight's context is `test` (source: `garden`) …
  - Rival: plays with `verdant/verdant.ls` instead of its own AI
  …
calls (9):
  1. Post test-leek/new name=Rival [main · session]
  2. Post test-leek/update id=<call 1 /id> data={"agility":0,"chips":[…],…} [main · session]
  …
  5. Post test-scenario/new name=Fight 12345678 [main · session]
  6. Post test-scenario/update id=<call 5 /id> data={"seed":123456789,"type":0} [main · session]
  7. Post test-scenario/add-leek scenario_id=<call 5 /id> leek=<call 1 /id> team=0 ai=verdant/verdant.ls [main · session]
  …
  9. Post ai/test-scenario scenario_id=<call 5 /id> ai_id=verdant/verdant.ls [main · key]
```

Our generator (`leekwars-scenario`) can play the same scenario locally; comparing its record
with the official one (`lw fight compare`) tells whether a divergence comes from the AIs'
inputs or from the engine (a parity bug for the viewer's compare mode).
