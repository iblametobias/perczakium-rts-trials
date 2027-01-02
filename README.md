## Native main menu

Run `cargo run --release` to open the main menu. Choose Offline (normal local game), Sandbox (debug tools), Host game (1–4 total players, including the host) or Join game (hostname or IPv4, optional port). The menu keeps your selection and address when returning from a game or cancelling a connection. Escape returns to the menu from a menu-launched session, unless it first cancels placement or a pending key sequence. F11 toggles fullscreen.

For direct launch, use `--offline`, `--sandbox`, `--host [players]` or `--join address[:port]`. Direct CLI sessions still exit on Escape.

## Controls

| Key / Input | Action |
|---|---|
| `Alt+1`–`Alt+4` | Control a team (switching clears the selection) |
| `Ctrl+1`–`Ctrl+9` | Store the selected units/buildings in a team-local control group |
| `1`–`9` | Recall a stored control group; dead entities are skipped |
| `0` | Stop controlling a team |
| `Left Click` / drag | Inspect a unit or building, or box-select units only |
| Double-click a friendly unit or building | Select all friendly entities of the same type visible on screen |
| Arrows / screen edges / middle-drag | Pan camera |
| Mouse wheel | Zoom around cursor |
| Click a production task / Ctrl + click | Queue 1 / up to 10 units across selected producers |
| `Shift` + select | Add to the selection |
| `Ctrl` + select | Remove from the selection |
| `Right Click` | Move units, attack clicked enemy, or set selected producers’ rally point |
| Press `A`, then left-click | Attack-move (pursue visible enemies, then continue) |
| `Delete` | Delete selected owned buildings (deleting HQ forfeits the match) |
| `Shift` + `Right Click` | Queue the order after the current ones |
| `E` | Clear the queue and stop (workers suspend automatic work until a new order) |
| `H` | Hold current position (workers suspend work) |
| Press `R`, then left-click | Attack-patrol between the starting centroid and destination |
| Cancel queue / Ctrl + click | Cancel last 1 / up to 10 tasks per selected building and refund their cost |
| `F1` | Cycle team targets (sandbox only) |
| `F3` | Toggle debug stats |
| `F` / `F11` | Toggle fullscreen |
| `B` (hold) | Build walls under the cursor (sandbox only) |
| `V` (hold) | Erase walls under the cursor (sandbox only) |
| `G` / `P` / `T` | Choose Warehouse / Producer / Tower (also in the building palette) |
| Left click in placement mode | Place the selected building |
| Right click / Escape in placement mode | Cancel placement |
| `Escape`/`Quit` | Cancel a pending sequence, return to the menu (or exit a CLI session) and print profiler statistics |

## Keybind configuration

Both clients load `keybinds.json` from their working directory (overrides merge with the compiled defaults; missing actions keep their defaults). Restart the native client or reload the browser page after editing. The table above lists defaults.

```json
{
  "attack_move": [["A"], ["LMB"]],
  "attack_move_queue": [["A"], ["SHIFT", "LMB"]],
  "bind_group_1": [["CTRL", "1"]]
}
```

Each action maps to one or two unordered key chords. Press and release A, then LMB, to attack-move. If a standalone chord also starts a sequence, both the action and the waiting state activate. A second matching chord takes priority over its standalone action. A nonmatching chord clears the prefix and is processed normally (A then RMB issues a normal order). Modifier presses alone do not consume the prefix; a held modifier is part of the next chord. The matcher has no timeout. Escape and changing input contexts cancel waiting. Held camera and painting controls remain continuous. Touch tools remain direct commands.

## Multiplayer

Deterministic lockstep over `renet`: the host's server thread stamps commands into 20 TPS ticks, every peer simulates them, and state hashes are compared every 20 ticks.

```sh
cargo run --release -- --host 2            # waits for 2 players, host included (1-4)
cargo run --release -- --join 192.168.1.10 # UDP 5000 by default
cargo run --release --bin server -- 2      # headless relay instead of --host, both players --join
```

Clients initially buffer three relay frames (100 ms between the first and third at
20 TPS), leaving two queued after the first step. The presentation clock adjusts
its pace by at most 10% to absorb jitter and catch up gradually. It never drops
simulation ticks or changes the fixed timestep. The network overlay reports queued
frames, playback state, network underruns and waits on flow-field jobs. A prolonged
network interruption still pauses playback, and slow simulation ticks still affect
rendering because simulation and rendering share a thread.

Everyone needs the same build. Each player controls one team. Debug wall editing and team-wide target cycling are disabled in multiplayer and normal offline games. Launch either the native or web binary with `--sandbox` to enable those tools offline. There is no encryption or authentication for the native relay (LAN or VPN only), and no rejoining. A disconnected player’s team remains in the simulation. The relay accepts at most 64 commands per player per tick, 5000 IDs per command, and a 48 KiB burst budget replenished at 4 KiB per tick. The network match configuration supports 512–4096 world units per axis and a population cap up to 5000 per team.

## Buildings

Each participating team starts with 250 mold, one worker and a completed HQ. The camera starts centred on your HQ and refocuses when switching teams. Use Fit in the browser to see the entire map. HQ trains workers for 30 mold (3 s). Workers collect up to 20 mold in 1 s or 20 ore in 8 s, delivering loads to the closest completed warehouse (HQ is a fallback). Mold deposits contain 60 each; ore seams contain 400 each, except 40-unit starter seams. Workers prefer mold until explicitly assigned to ore or mold is exhausted. Workers prioritize unfinished buildings when not carrying resources or when no completed drop-off exists. Right-click a deposit or blueprint to assign a worker. Shift-right-click queues a work assignment behind current movement or a work/delivery cycle; an ordinary movement order cancels queued work. Shift-left-click after A or R queues attack-move or patrol. A queued patrol runs its preceding movement waypoints once before looping.

Place a Warehouse (80 resources, 5 worker-seconds) or Producer (120 resources, 8 worker-seconds) to reserve a footprint and create a blueprint. Workers complete construction, multiple workers accelerate it. A Producer trains infantry, scouts, heavy infantry and ranged units, researches +50% speed for future infantry, scouts, heavy and ranged units (1500 mold, 15 s) and unlocks cannon production (5% of the initial map ore reserve, 20 s). Both upgrades apply to the entire team, including future producers. Each research task can only be pending once per team. Existing units, cannons and workers retain their original speed. Cannons cost 600 mold + 400 ore and take 12 s. Production queues reserve resources and population for unit tasks, and Ctrl-click queues up to 10. Cancel removes the most recently queued task per selected building and refunds its full cost, even if it is currently active. Ctrl-click cancels up to ten per building. Destroying a building does not refund its queue. Rally points shared by producers form one group. F3 toggles the debug stats. The cannon has 200–400 edge-to-edge range, 35 damage, half its former splash area, double radius, quadruple mass and half its former speed. All units turn at 15 degrees per tick and drive forward.

A Tower (150 resources, 9 worker-seconds) has 650 HP and automatically deals 18 damage once per second to the nearest visible hostile unit within 80 units of its footprint. It does not attack buildings or fire during construction.

Choose a team, then a building in the palette or press G/P/T. Normal matches provide headquarters at the start. The green or red preview reflects availability, affordability and the tile-aligned footprint (4×4 tiles). Click to place, or on touch/pen tap to preview and press Place. Right click, Escape or Cancel exits placement mode. Purchases reserve space and resources at the scheduled tick if the footprint is clear and the team has resources; workers must finish construction. Multiplayer commands are restricted to your own team; competing commands are resolved in relay order. A valid preview is advisory because the simulation rechecks it when the command executes.

The Headquarters occupies 8×8 tiles (four times regular building area) and has 2,000 HP. Each team starts with one completed HQ and cannot build another while it exists. The simulation supports a free HQ blueprint taking 8 worker-seconds in custom scenarios, but normal client palettes intentionally omit the HQ because every participant starts with one. Losing the HQ, or losing every worker before a completed HQ exists, eliminates the team, stops its orders, combat and production. The last surviving team wins; simultaneous elimination of all remaining teams is a draw. Single-team sandbox matches do not end automatically. Deleting your own building does not refund resources.

Right-click with producers selected to set their rally points. Newly produced units automatically move there, sharing a formation and flow field with other producers at that destination. Cannons have 100 HP, a 3 s reload and 35 nominal damage at one tile. Splash follows inverse-square falloff out to approximately 4.24 tiles. It damages enemies only, including buildings.

Normal matches generate weighted cellular terrain with eroded mountain boundaries, ponds and water cores, clear spawn zones and connected spawn areas. The multiplayer host sends the map seed and participant count in the start message. The offline/web sandbox supports up to four manually controlled teams. The stress fixture retains the original walls and pre-spawned armies.

## Unit roster

All costs and combat values are initial balance values, subject to playtests. Speeds are world units per second before research.

| Unit | Cost | Train time | HP | Speed | Radius | Attack |
|---|---:|---:|---:|---:|---:|---|
| Infantry | 20 | 3 s | 100 | 20 | 1.6 | 8 melee / 0.5 s, 5 ranged / 1.5 s |
| Scout | 25 | 2.5 s | 55 | 32 | 1.2 | 4 melee / 0.6 s |
| Heavy | 100 mold + 100 ore | 6 s | 220 | 14 | 2.4 | 15 melee / 0.7 s |
| Ranged | 40 mold + 10 ore | 4.5 s | 75 | 18 | 1.6 | 12 damage / 1.2 s, 2–64 range |
| Cannon | 600 mold + 400 ore | 12 s | 100 | 10 | 3.2 | 35 splash / 3 s, 200–400 range |
| Worker | 30 | 3 s | 100 | 20 | 1.6 | Unarmed |

Units fire while idle, holding position or on attack orders, not during ordinary moves. Infantry remains the original general-purpose hybrid unit. Scouts are faster and weaker, heavies anchor the front, ranged units fight from behind, and workers collect resources. All units use fixed-point stats.

## Economic pathfinding

Automated workers retain independent mining, delivery and construction jobs, but
route through shared destination-keyed fields (deposit ID or building ID).
Building fields seed every walkable tile center within interaction range, so
workers approach the cheapest reachable side instead of chasing a moving
approach point. Orders issued to soldiers and manual worker move orders retain the
existing crowd-aware military flow fields and formations.

Economic fields use static terrain costs, a 147-bucket reverse Dijkstra queue, and
shared, lazily memoized terrain edges. Steering uses local collision avoidance
and bounded four-tile lookahead rather than full-map string pulling.
Searches consume at most 8192 queue pops per simulation tick, including stale
entries. Workers use settled cells before the search completes and try short,
unobstructed direct paths while waiting. No economic job waits on a flow batch.

Completed fields persist across trips. The cache keeps up to 64 fields or 32 MiB
of direction data, whichever is smaller, and pins active routes even when this
exceeds the inactive-cache target. A field uses one byte per tile. The terrain
memo uses two bytes per tile, and a single search has temporary cost and queue
storage. Terrain edits, building placement and destruction invalidate economic
paths; depleted deposit fields are removed. Static economic fields need no
periodic crowd refresh. All scheduling and eviction use deterministic order and
tick counters, never elapsed time.

`update_economic_fields` measures economic cache and search work per tick.
`economic_flow_stats()` reports completed cached fields, pending/in-progress
fields, total builds, cached destination reactivations and the last tick's queue
pops. `update_flow_fields` and flow batch waits continue to report military routing.

Run the worker-only performance fixture:

```sh
cargo test --lib worker_pathfinding_profile -- --ignored --nocapture
```

## Formations

A move order gives every unit a post in a block about `sqrt(n)` wide, centred on the destination and facing away from where the group started. Mixed formations prioritize heavies, infantry, scouts, ranged units, cannons and workers from front to back. Units within each role preserve spatial ordering. Slots account for the largest collider and larger units check clearance on pulled navigation shortcuts. The travel pace is based on the slowest unit still on the same active order; avoidance and docking remain local. Military crowd costs weight occupied area by collider size and use the greater of infantry speed and the routed group pace as the reference speed. Units travel by the flow field, head straight for their post once it is in sight and close enough, and go back to it if pushed off. A post has to be in plain view of the destination, so formations do not wrap behind walls; if there is not room for everyone, the rearmost units get no post. With queued orders only the last one forms up.

## Browser viewer

A separate headless binary runs the demo simulation and serves a browser-based canvas viewer. It does not open a Macroquad window.

```sh
cargo run --release --bin web
```

Open <http://127.0.0.1:8080> in your browser. The browser has separate top and bottom docks. The top dock (F3 to show) reports the simulation tick, measured ticks per second, average and peak update time, active unit count, and map dimensions. The bottom dock contains team controls, per-team population cap presets (200 to 5000), and map-area presets (1x is quarter-size, 2x is half-size, 4x is the original size, 8x is double-size, and 16x is quadruple-size by area). Select landscape or portrait, 1–4 players and the desired population cap, then press Apply / new map to restart the scenario.

Browser controls: Alt+1–4 control a team, Ctrl+1–9 stores a group, 1–9 recalls it, `0` observes, left-drag selects units, double-click selects visible entities of the same type, `Shift` adds to the selection, `Ctrl` removes, right-click issues a move, explicit attack, or rally order, press A, then left-click to attack-move, Delete removes selected buildings, `Shift` + right-click queues it, `E` stops the selected units, `H` holds position, press R, then left-click to patrol, and in sandbox mode only `F1` cycles team targets, hold `B` or `V` while dragging the mouse to build or erase walls; arrow keys, screen edges and middle-drag pan, and the wheel zooms.

Touch controls: pinch zooms and two fingers pan with any tool. The toolbar picks what one finger does: `Pan`, `Select` (tap or box, with `Add`/`Remove` toggles), `Move` and `Attack move` (tap to order, with a `Queue` toggle), `Patrol` (tap a destination, with a `Queue` toggle); `Wall` and `Erase` are available in sandbox mode. `Stop` and `Fit` float over the map. Team, population cap, map size and `Next targets` are in the menu on phones and in the bottom dock on tablets. Narrow or short screens get a smaller top dock.

The server binds to `127.0.0.1:8080` by default. To expose it to other devices on a trusted network, configure a private password of at least 16 characters, then pass a bind address explicitly:

```sh
export PERCZAKIUM_WEB_TOKEN=YOUR_PRIVATE_PASSWORD
cargo run --release --bin web -- --bind 0.0.0.0:8080
```

Open the server IP and port in your browser and authenticate as user `rts` with the configured password. The web viewer requires a matching Host and, when supplied, Origin, as well as JSON for POST requests. HTTP Basic authentication is not encrypted, so use a trusted network or VPN only. Local processes remain trusted unless you also set a password for loopback use.

## Defaults

- 4 teams, each with one worker, one completed HQ and 250 resources.
- 20 simulation ticks per second.
- Map size: 1920 × 1080.
- Native population cap: 800 per team.
- Profiler hidden by default; F3 toggles it. Statistics retain the latest 8192 samples per profiler.

## Simulation architecture

- `sim_math` defines `SimScalar = fixed::types::I48F16`, `SimVec2` and integer `TileVec2`. Decimal constants use `s!` (compile-time fixed-point parsing). Vector operations check overflow and multiply-add, division and square roots run in 64-bit integers.
- `Game::update()` advances exactly one 20 TPS tick with a constant Q48.16 timestep (3277 raw units). `UpdateManager` only schedules ticks; wall-clock profiling never changes simulation state.
- `Renderer` owns textures/team colors. `presentation` converts simulation coordinates to Macroquad and quantizes input once. Interpolation uses converted previous/current positions and never writes back.
- Map path costs, tile indices, command ticks and entity IDs remain integers. Ray traversal compares integer cross-products, including horizontal and vertical rays, with a fixed y-before-x tie break.
- Orders are queued for explicit ticks. Collision bodies, flow IDs, team/unit IDs and command recipients are ordered consistently. `state_hash()` encodes raw fixed bits and integer values using little-endian, fixed-width fields; it excludes presentation, profiling and worker readiness.

### Numeric contract

The supported map dimensions are 8 to 16000 world units per axis; external world coordinates are bounded to ±16000. Q48.16 has a resolution of 2^-16 and scalar range [-2^47, 2^47 - 2^-16]. The squared distance of opposite corners of that coordinate range is 2,048,000,000 (within the scalar range). Integer square roots and checked vector arithmetic avoid intermediate overflow. The documented limits assume built-in mass/radius/thrust and normal simulation APIs; arbitrary ECS mutation or future extreme unit types require another range audit. Input conversion clamps exceptionally remote finite pointer coordinates, rejecting NaN/Inf.

The library is designed for bit-reproducible simulation given identical initial state, IDs, tick-stamped commands in identical order and the same simulation version. Fixed arithmetic cannot by itself guarantee network determinism: serialization, entity allocation, queue synchronization, and cross-platform replay verification remain necessary. `state_hash` is a diagnostic checksum, not a cryptographic proof. The test replay reports a digest covering all 300 tick hashes with `cargo test replay_matches_across_architectures -- --nocapture`. The gameplay-5 hash format changed, so the former golden digest is obsolete. Compare exported files under `target/determinism` between machines, or set `PERCZAKIUM_REPLAY_DIGEST` to a verified hexadecimal digest to enforce an exact match.

## Data-driven unit stats

Edit `data/units.json` and restart the game. The file contains an array of unit and building definitions. The game parses it once at startup and builds ECS components from the resulting immutable registry. Set `PERCZAKIUM_STATS` to an alternative JSON path to try a ruleset. Binaries started outside the repository use their embedded default if the file is absent.

- `id`: stable numeric identity (0–255). Keep the existing IDs 0–9 unchanged. New mobile types use free IDs from 10 onwards.
- `name`: unique machine-readable name used by spawn and upgrade references.
- `hp`: maximum health. Exactly one of `movement` and `building` is required.
- `vision`: sight radius in world units, required for every definition.
- `movement`: radius, speed (world units/sec), mass, resistance per unit mass, formation rank, optional worker flag and speed-research multiplier.
- `building`: footprint side in tiles, placement cost, construction work and optional rally support. The four built-in building roles retain their existing placement and economy code.
- `attack`: zero or one melee attack and one projectile-based ranged attack for a mobile unit. A building supports one direct attack. Damage, min/max range, reload, projectile speed/radius/TTL and splash are data-driven. Reload and TTL use simulation ticks.
- `abilities`: stable ability ID, UI slot (0–7), priority, cost, duration in ticks and optional technology requirements. At 20 TPS, 60 ticks equals 3 seconds. Exactly one action: `spawn`, `technology`, or `upgrade`.

For example, an infantry upgrade may be added to infantry's abilities after defining a mobile unit named `armored_infantry` with a free unit ID:

```json
{
  "id": 8,
  "ui_slot": 0,
  "priority": 2,
  "requires": ["unlock_cannon"],
  "time": 60,
  "cost": 45,
  "upgrade": "armored_infantry"
}
```

Ability IDs are globally unique (0–255). The highest-priority eligible ability wins a slot; equal priorities favor the lowest ability ID. Eligibility checks technology, ownership and construction before affordability. A queued research reserves its technology across the team. Research unlocks actions for every entity on the team. Upgrades replace mobile components in place, keep the same entity ID, position, team, heading and health fraction, and reset commands and weapon cooldowns. An upgrade waits if the new collider does not fit. Building-to-building upgrades are not supported yet.

Existing producer scenario fixtures still support an explicit basic infantry price/build-time override. The live game's defaults come from JSON. The cannon radius retains its exact original Q48.16 value (3.20001220703125). Movement and attack scalars are parsed directly into fixed-point decimals without floating-point intermediates.

All multiplayer peers need identical ruleset data and the same new protocol version. The server sends a ruleset fingerprint at match start, and the fingerprint participates in deterministic state hashing.

### Gameplay 6 economy and terrain

Normal seeded matches use cellular terrain with larger weighted starting regions, eroded
mountain boundaries, ponds and water cores. Open and pond tiles allow movement; pond
movement has tenfold resistance and tenfold base path cost. Rocky and mountain tiles are
solid and stop projectiles. Water stops movement but does not stop projectiles.
Buildings require open terrain.

Workers carry one resource type per load. Right-click a deposit to prioritize its resource
type on repeated trips. Mold deposits contain 60 each. Ore seams contain 400 each, apart
from 40-unit starter seams. Mold takes 20 ticks per extraction and ore takes 160 ticks.
Building construction costs and the existing JSON `cost` field remain mold costs.
Abilities accept an optional integer `ore_cost`. Cannon unlock research replaces that
field with 5% of the generated map's initial ore reserve (rounded down, minimum 1);
the configured cost is used in scenarios without deposits. Cancellations refund both
resources. The optional JSON `armor` field subtracts flat damage per hit, to a minimum
of zero damage.

The existing `resources(team)` accessor reports mold. Use `ore(team)` for ore.
The wire protocol changed; update all peers together.
