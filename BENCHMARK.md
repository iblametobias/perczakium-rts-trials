
## x86_64-linux, 4 threads, release, commit 8577a44-dirty

300 ticks after 20 warmup, scaled map, budget 50 ms per tick.

|units|avg|med|p99|max|determinism|
|-|-|-|-|-|-|
|100|374.89µs|374.70µs|659.41µs|729.01µs|ok `1b3091e34aec584c`|
|400|991.98µs|997.91µs|1.42ms|1.52ms|ok `bde7f40b74de6b48`|
|1600|2.80ms|2.71ms|3.65ms|3.71ms|ok `2fefc9624f4a3657`|
|10000|15.74ms|15.43ms|19.69ms|20.46ms|ok `ae54e6ce942ad7a9`|
|40000|73.44ms|73.08ms|86.07ms|90.01ms|ok `dec1530b69fc224c`|

## Worker pathfinding, x86_64 Linux, optimized dev profile

Same deterministic fixture before (3630557, gameplay 4) and after:
64 workers, four deposits, four warehouses, 1920 × 1080 map, 240 ticks,
four Rayon simulation threads, no warmup. The fixture is available as
`cargo test --lib worker_pathfinding_profile -- --ignored --nocapture`.

|metric|before|after|
|-|-:|-:|
|Update average|54.22 ms|0.994 ms|
|Update median|5.94 ms|0.850 ms|
|Update p99|433.59 ms|2.81 ms|
|Military flow batches|79|0|
|Military flow waits|79|0|
|Economic fields built|n/a|8|
|Resources delivered|880|1180|

The new economic phase averaged 81.95 µs per tick (p99 851.28 µs).
These are single-run wall-clock results on the development machine, not a
guarantee for other hardware or mixed military/economic scenarios. Navigation
behavior differs intentionally, so worker trajectories and delivery timings are
not identical to the old implementation.
