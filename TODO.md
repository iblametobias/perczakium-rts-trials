# TODO

## Determinism
1. [x] Determinism: same initial state, fixed timestep and tick-stamped commands give the same simulation
   1. [x] Route all player input through a `Command` queue stamped with a tick
   2. [x] State hash per tick + test across different thread counts
   3. [x] Authoritative simulation uses Q32.32 fixed point, exact integer ray traversal, and canonical state hashing
   4. [ ] Verify replay digest on different hardware/OS and implement network-stable entity IDs and command ordering

## Cleanup
2. [ ] README: fix unit count (says 400 per team, `main.rs` spawns 2500)
3. [ ] `UpdateManager`: cap the accumulator so a long hitch doesn't cause a fast-forward
4. [ ] Re-run benchmarks with async flow fields, add a row to `BENCHMARK.md` (include `flow_fields` timing and batch waits)

## Combat
5. [ ] Health component, death/despawn (check selection and orders handle dead units)
6. [ ] Target acquisition through the spatial index, team-aware
7. [ ] Attack range, cooldown, damage (apply in a deterministic order)
8. [ ] Attack-move order (wire up `Order::_attack`)
9. [ ] Health bars

## Multiplayer
10. [ ] Lockstep over `renet`

## Backlog
11. [ ] Unit types with different speed and size
12. [ ] Camera: WASD / edge pan instead of following the mouse position
13. [ ] Minimap
