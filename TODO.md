# TODO

## Milestone 1: Playable RTS match

The priority is a complete multiplayer gameplay loop: gather resources, build a base, produce an army, fight and win. Keep the existing renderer and simulation architecture until gameplay exposes a concrete limitation.

### Units and combat
- [x] Health, damage, death and deterministic despawning
- [x] Team-aware target acquisition through the spatial index
- [x] Melee attacks, ranged attacks, projectiles and cooldowns
- [x] Health bars for wounded units
- [x] Group movement, queued move orders and formations
- [x] Define infantry, scouts, heavy infantry, ranged units, cannons and workers
  - [x] Explicit unit identity, costs, stats and weapons
  - [x] Mixed formation role ranks, shared travel pace, largest-collider slots and larger-unit shortcut clearance
- [x] Attack-move, explicit attack targets and engagement behavior
- [x] Cannon area-damage test unit
- [x] Stop and clear queued orders
- [x] Hold-position behavior
- [x] Repeating attack-patrol orders
- [ ] Balance unit costs, combat statistics and movement speeds

### Economy and buildings
- [x] Active worker mining, delivery and finite seeded resource deposits
- [x] Destination-keyed shared economic flow fields with bounded search work
- [x] Player-controlled production and population caps
- [x] Solid building footprints and spawn placement
- [x] Player-controlled building placement with a footprint preview
- [x] Reject blocked or out-of-map footprints at command execution
- [x] Building resource costs
- [x] Worker-built blueprints, construction time and deposit/footprint restrictions
- [x] Defensive tower with automatic hostile-unit targeting
- [x] Building health, destruction and restoration of occupied map tiles
- [x] Select buildings and inspect their properties
- [x] Replace automatic production with player-controlled production queues
  - [x] Queue Make Unit tasks
  - [x] Multi-building queues and Ctrl-click batches (up to 10)
  - [x] Select unit type and cancel production with refunds
  - [x] Validate resources and population limits
  - [x] Set rally points
- [x] Delete owned buildings
- [x] Define the initial economy and population rules
- [x] Team-wide speed research and cannon unlock with duplicate research prevention

### UI and controls
- [ ] Separate game UI state from simulation and world rendering
- [ ] Build a native HUD using the existing Macroquad renderer
  - [ ] Resource and population bar
  - [ ] Unit and building selection panel
  - [ ] Context-sensitive command grid
  - [ ] Production queue and construction progress
  - [ ] Minimap with camera viewport
  - [ ] Tooltips, costs and command feedback
- [ ] Prevent UI interaction from triggering world commands
- [x] Persistent camera with arrow keys, edge pan, middle drag and zoom
- [x] Same-type double-click selection, unit-only area selection and single-unit stats
- [x] Shared configurable one- and two-chord keybind matcher for native and browser clients
- [x] Control groups and additional keyboard shortcuts
- [x] Native and browser commands for hold, patrol, tower placement and queue cancellation
- [x] Restrict debug map editing and target cycling to explicit offline sandbox sessions
- [x] Native main menu and host/join screens (existing CLI options)
- [ ] Additional match settings
- [ ] Use egui for debugging, profiling and settings if needed
- [ ] Keep HUD layout and input independent of the future rendering backend

### Match flow
- [x] Separate playable scenarios from the benchmark/demo world
- [x] One-worker, completed-HQ start, HQ-centred camera and HQ elimination rules
- [x] Seeded cellular terrain with eroded mountain ridges, ponds, mold and rocky ore seams
- [x] Separate mold/ore balances, production costs and flat armor
- [ ] Playtest Gameplay 6 map density, extraction pacing and the research economy
- [x] Define starting resources, units and spawn positions
- [x] Remove automatic opening orders from normal matches
- [ ] Assign players and teams through match settings
- [x] Define victory, defeat and elimination conditions
- [ ] End-of-match screen and return to lobby
- [ ] Playtest a complete two-player match and iterate on balance

## Milestone 2: Multiplayer stability

- [x] Deterministic lockstep over renet
- [x] Headless relay server and host/join support
- [x] Periodic peer state-hash comparison and desync detection
- [x] Client jitter buffer, bounded multiplayer catch-up and pacing correction
- [x] Network queue, underrun and flow-wait telemetry
- [ ] Measure flow-field batch build times, deadline misses and wait durations
- [ ] Test worker allocation and a longer shared apply delay on slow CPUs
- [ ] Validate ownership, costs and legality of new gameplay commands on every peer
- [x] Add gameplay part 5 command round-trip, ownership, formation, research, cancellation, tower and cross-thread replay tests
- [ ] Run the part 5 Rust test suite and verify multiplayer and cross-architecture replay on actual hardware; pin the new golden replay digest
- [ ] Expand end-to-end multiplayer tests to cover sustained economy, construction and all new units
- [ ] Test different CPU architectures, connection latencies and sustained packet loss
- [ ] Handle disconnects, player departures and stalled peers cleanly
- [ ] Add network latency and frame-time telemetry

## Milestone 3: Expand gameplay

- [ ] Fog of war and line of sight
- [x] Resource nodes and active gathering
- [x] First expanded unit roster and defensive tower
- [ ] Additional specialized unit and building roles after balance playtests
- [x] Team-wide research foundation
- [ ] Expanded technology and progression
- [ ] AI opponents and skirmish mode
- [x] Procedural, seeded map generation and tile editing
- [ ] Replay and spectator support
- [x] Bring the web viewer up to date with gameplay part 5 commands and roster

## Technical backlog

Only prioritize these tasks if profiling or playtests show a gameplay limitation.

### Performance
- [ ] Cap the offline UpdateManager accumulator after a long hitch
- [ ] Re-run benchmarks with async flow fields and combat; update BENCHMARK.md with average, median, p99, max and flow waits
- [x] Separate shared economic flow fields from military orders
- [ ] Profile mixed formations and larger-unit shortcut clearance
- [ ] Optimize remaining military flow-field generation and scheduling where measured
- [ ] Balance simulation and flow-field worker pools across CPU configurations
- [ ] Separate simulation and rendering using immutable render snapshots
- [ ] Move network I/O off the render thread if profiling justifies it
- [ ] Adapt client jitter buffer to measured network conditions
- [ ] Evaluate higher tick rates and larger unit counts against gameplay requirements

### Rendering
- [ ] Replace demo shapes with original unit and building visuals
- [ ] Add visual feedback for orders, attacks and construction
- [ ] Batch world and UI rendering where needed
- [ ] Evaluate a custom renderer once Macroquad becomes a measured limitation

## Completed foundations

- [x] Fixed-step simulation at 20 TPS with Q48.16 fixed-point arithmetic
- [x] Exact integer ray traversal and canonical state hashing
- [x] Tick-stamped command queue and deterministic command ordering
- [x] Stable entity IDs, deterministic replay and cross-thread/cross-platform verification
- [x] Spatial indexing, collision resolution and steering
- [x] Direction-aware crowd avoidance and asynchronous flow-field generation
- [x] Deterministic flow-field apply barriers
- [x] Interpolated rendering and unit selection
- [x] Browser simulation viewer with desktop and touch controls
- [x] README default unit-count correction
