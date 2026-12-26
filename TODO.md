# TODO

## Determinism
1. [ ] Determinism: same commands give the same simulation
   1. [ ] Route all player input through a `Command` queue stamped with a tick
   2. [ ] State hash per tick + test across different thread counts
   3. [ ] Decide on floats: same binary only, or cross-platform (fixed point / libm)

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
