## Controls

| Key / Input | Action |
|---|---|
| `1`/`2`/`3`/`4` | Control a team (switching clears the selection) |
| `0` | Stop controlling a team |
| `Left Click` / drag | Inspect a unit or building, or box-select units only |
| Double-click a friendly unit or building | Select all friendly entities of the same type visible on screen |
| Arrows / screen edges / middle-drag | Pan camera |
| Mouse wheel | Zoom around cursor |
| Click Make unit or Make cannon / Ctrl + click | Queue 1 / up to 10 units across selected producers |
| `Shift` + select | Add to the selection |
| `Ctrl` + select | Remove from the selection |
| `Right Click` | Move units, attack clicked enemy, or set selected producers’ rally point |
| `A` then `Right Click` | Attack-move (engage enemies in range, then continue) |
| `Delete` | Delete selected owned buildings (deleting HQ forfeits the match) |
| `Shift` + `Right Click` | Queue the order after the current ones |
| `E` | Clear the queue and stop |
| `F1` | Cycle team targets |
| `B` (hold) | Build walls under the cursor |
| `V` (hold) | Erase walls under the cursor |
| `G` / `P` | Choose Gatherer / Producer (also in the building palette) |
| Left click in placement mode | Place the selected building |
| Right click / Escape in placement mode | Cancel placement |
| `Escape`/`Quit` | Exit and print profiler statistics |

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

Everyone needs the same build. Each player controls one team; walls are shared and `F1` is disabled. There is no encryption or authentication (LAN or VPN only), and no rejoining.

## Buildings

Each participating team starts with 150 resources, a Headquarters, a Gatherer, a Producer and no units or opening orders. A Gatherer costs 50, has 300 HP and adds 25 resources every 10 s. A Producer costs 100, has 500 HP and waits for player tasks. Select a Producer and press Make unit to pay 10 resources and add a unit to its FIFO queue. A unit takes 2 s and waits if its spawn area is blocked. Production batches distribute tasks to the shortest selected producer queue first, breaking ties by time remaining, then building ID. Each accepted task commits resources and population immediately. Ctrl-click queues up to 10 total, stopping at resource or cap limits. The default cap is 800 per team, counting paid tasks. Destroyed buildings lose all queued tasks without refunds. Enemy units attack buildings with their usual weapons when no enemy unit is in the weapon's range. Walls and friendly buildings block projectiles; destroyed buildings release their tiles and trigger flow-field rebuilding.

Choose a team, then a building in the palette or press G/P. The green or red preview reflects affordability and the tile-aligned 4×4 footprint. Click to place, or on touch/pen tap to preview and press Place. Right click, Escape or Cancel exits placement mode. Purchases execute instantly at the scheduled tick if the footprint is clear and the team has resources. Multiplayer commands are restricted to your own team; competing commands are resolved in relay order. A valid preview is advisory because the simulation rechecks it when the command executes.

The Headquarters occupies 8×8 tiles (four times regular building area) and has 2,000 HP. It cannot be purchased. Losing it eliminates the team, stops its orders, combat and production. The last surviving team wins; simultaneous elimination of all remaining teams is a draw. Single-team sandbox matches do not end automatically. Deleting your own building does not refund resources.

Right-click with producers selected to set their rally points. Newly produced units automatically move there, sharing a flow field per producer. Cannon production costs 1,000 resources and takes 2 s. A cannon has 100 HP, 400 world units (50 tiles) of range, a 3 s reload and 50 nominal damage at one tile. Splash is capped at 50 inside one tile, then follows inverse-square falloff out to six tiles. It damages enemies only, including buildings.

Normal matches generate terrain from two fixed-point 2D Perlin FBM fields, with clear spawn zones and connected spawn areas. The multiplayer host sends the map seed and participant count in the start message. The offline/web sandbox supports up to four manually controlled teams. The stress fixture retains the original walls and pre-spawned armies.

## Formations

A move order gives every unit a post in a block about `sqrt(n)` wide, centred on the destination and facing away from where the group started. Front units take front posts. Units travel by the flow field, head straight for their post once it is in sight and close enough, and go back to it if pushed off. A post has to be in plain view of the destination, so formations do not wrap behind walls; if there is not room for everyone, the rearmost units get no post. With queued orders only the last one forms up.

## Browser viewer

A separate headless binary runs the demo simulation and serves a browser-based canvas viewer. It does not open a Macroquad window and adds no dependencies.

```sh
cargo run --release --bin web
```

Open <http://127.0.0.1:8080> in your browser. The browser has separate top and bottom docks. The top dock reports the simulation tick, measured ticks per second, average and peak update time, active unit count, and map dimensions. The bottom dock contains team controls, per-team population cap presets (200 to 5000), and map-area presets (1x is quarter-size, 2x is half-size, 4x is the original size, and 8x is double-size). Changing either preset restarts the scenario with the selected settings.

Browser controls: `1`-`4` control a team, `0` observes, left-drag selects units, double-click selects visible entities of the same type, `Shift` adds to the selection, `Ctrl` removes, right-click issues a move, explicit attack, or rally order, A then right-click attack-moves, Delete removes selected buildings, `Shift` + right-click queues it, `E` stops the selected units, `F1` cycles team targets, `B` builds walls, `V` erases walls, arrow keys, screen edges and middle-drag pan, and the wheel zooms.

Touch controls: pinch zooms and two fingers pan with any tool. The toolbar picks what one finger does: `Pan`, `Select` (tap or box, with `Add`/`Remove` toggles), `Move` and `Attack move` (tap to order, with a `Queue` toggle), `Wall` and `Erase`. `Stop` and `Fit` float over the map. Team, population cap, map size and `Next targets` are in the menu on phones and in the bottom dock on tablets. Narrow or short screens get a smaller top dock.

The server binds to `127.0.0.1:8080` by default. To expose it to other devices on a trusted network, pass a bind address explicitly:

```sh
cargo run --release --bin web -- --bind 0.0.0.0:8080
```

Binding to `0.0.0.0` exposes the command API to the network. Use it only on a trusted network.

## Defaults

- 4 teams, each with no units, 150 resources, a Gatherer and a Producer.
- 20 simulation ticks per second.
- Map size: 1920 × 1080.
- Profiler displayed during simulation.

## Simulation architecture

- `sim_math` defines `SimScalar = fixed::types::I48F16`, `SimVec2` and integer `TileVec2`. Decimal constants use `s!` (compile-time fixed-point parsing). Vector operations check overflow and multiply-add, division and square roots run in 64-bit integers.
- `Game::update()` advances exactly one 20 TPS tick with a constant Q48.16 timestep (3277 raw units). `UpdateManager` only schedules ticks; wall-clock profiling never changes simulation state.
- `Renderer` owns textures/team colors. `presentation` converts simulation coordinates to Macroquad and quantizes input once. Interpolation uses converted previous/current positions and never writes back.
- Map path costs, tile indices, command ticks and entity IDs remain integers. Ray traversal compares integer cross-products, including horizontal and vertical rays, with a fixed y-before-x tie break.
- Orders are queued for explicit ticks. Collision bodies, flow IDs, team/unit IDs and command recipients are ordered consistently. `state_hash()` encodes raw fixed bits and integer values using little-endian, fixed-width fields; it excludes presentation, profiling and worker readiness.

### Numeric contract

The supported map dimensions are 8 to 16000 world units per axis; external world coordinates are bounded to ±16000. Q48.16 has a resolution of 2^-16 and scalar range [-2^47, 2^47 - 2^-16]. The squared distance of opposite corners of that coordinate range is 2,048,000,000 (within the scalar range). Integer square roots and checked vector arithmetic avoid intermediate overflow. The documented limits assume built-in mass/radius/thrust and normal simulation APIs; arbitrary ECS mutation or future extreme unit types require another range audit. Input conversion clamps exceptionally remote finite pointer coordinates, rejecting NaN/Inf.

The library is designed for bit-reproducible simulation given identical initial state, IDs, tick-stamped commands in identical order and the same simulation version. Fixed arithmetic cannot by itself guarantee network determinism: serialization, entity allocation, queue synchronization, and cross-platform replay verification remain necessary. `state_hash` is a diagnostic checksum, not a cryptographic proof. The test replay reports a digest covering all 300 tick hashes with `cargo test identical_runs_are_bit_identical -- --nocapture`.
