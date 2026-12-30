## Controls

| Key / Input | Action |
|---|---|
| `1`/`2`/`3`/`4` | Control a team (switching clears the unit selection) |
| `0` | Stop controlling a team |
| `Left Click` / drag | Select a unit or all units in a box |
| `Shift` + select | Add to the selection |
| `Ctrl` + select | Remove from the selection |
| `Right Click` | Order the selection, or the whole team if nothing is selected |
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

Each team in the demo starts with two buildings. The gatherer (square mark) adds 25 resources every 5 s. The producer (round mark) spends 10 and builds a unit in 2 s, up to twice the starting team size. Built units appear idle next to the producer. Buildings are solid like walls, cannot be erased and take no damage.

Choose a team, then a building in the palette or press G/P. The green or red preview shows its tile-aligned 4×4 footprint. Click to place, or on touch/pen tap to preview and press Place. Right click, Escape or Cancel exits placement mode. Placement is currently free and instantaneous at the scheduled simulation tick. The footprint must be inside the map and clear of walls, buildings and unit colliders. Multiplayer placement is restricted to your own team; conflicting commands are resolved in relay order. A valid preview is advisory because the simulation rechecks it when the command executes.

## Formations

A move order gives every unit a post in a block about `sqrt(n)` wide, centred on the destination and facing away from where the group started. Front units take front posts. Units travel by the flow field, head straight for their post once it is in sight and close enough, and go back to it if pushed off. A post has to be in plain view of the destination, so formations do not wrap behind walls; if there is not room for everyone, the rearmost units get no post. With queued orders only the last one forms up.

## Browser viewer

A separate headless binary runs the demo simulation and serves a browser-based canvas viewer. It does not open a Macroquad window and adds no dependencies.

```sh
cargo run --release --bin web
```

Open <http://127.0.0.1:8080> in your browser. The browser has separate top and bottom docks. The top dock reports the simulation tick, measured ticks per second, average and peak update time, active unit count, and map dimensions. The bottom dock contains team controls, unit-count presets (400, 1600, or 10000 total units), and map-area presets (1x is quarter-size, 2x is half-size, 4x is the original size, and 8x is double-size). Changing either preset restarts the scenario with the selected settings.

Browser controls: `1`-`4` control a team, `0` observes, left-drag selects, `Shift` adds to the selection, `Ctrl` removes, right-click issues an order, `Shift` + right-click queues it, `E` stops the selected units (or the whole team), `F1` cycles team targets, `B` builds walls, `V` erases walls, middle-drag pans, and the wheel zooms.

Touch controls: pinch zooms and two fingers pan with any tool. The toolbar picks what one finger does: `Pan`, `Select` (tap or box, with `Add`/`Remove` toggles), `Move` (tap to order, with a `Queue` toggle), `Wall` and `Erase`. `Stop` and `Fit` float over the map. Team, unit count, map size and `Next targets` are in the menu on phones and in the bottom dock on tablets. Narrow or short screens get a smaller top dock.

The server binds to `127.0.0.1:8080` by default. To expose it to other devices on a trusted network, pass a bind address explicitly:

```sh
cargo run --release --bin web -- --bind 0.0.0.0:8080
```

Binding to `0.0.0.0` exposes the command API to the network. Use it only on a trusted network.

## Defaults

- 4 teams, each with 400 units.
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
