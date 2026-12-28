
## x64-linux, node v22.17.1, 1 thread, commit b495863-dirty

300 ticks after 20 warmup, scaled map, budget 50 ms per tick.

Times are per tick after warmup. `flow_fields` is per invocation (only ticks that apply, submit or build) and includes warmup.

|units|avg|med|p99|max|flow avg|flow p99|determinism|
|-|-|-|-|-|-|-|-|
|100|435.05µs|395.28µs|960.66µs|1.13ms|224.93µs|2.40ms|ok `e65ab9f30faf9108`|
|400|1.59ms|1.50ms|2.92ms|3.30ms|433.49µs|1.28ms|ok `c2df9a4b560f062d`|
|1600|6.21ms|5.95ms|10.80ms|11.15ms|1.98ms|5.54ms|ok `bc7116e63a6f67bd`|
|10000|41.47ms|34.44ms|78.77ms|86.83ms|16.92ms|44.05ms|ok `ad27e73363086d15`|
|40000|240.20ms|201.65ms|564.29ms|597.94ms|122.61ms|373.46ms|ok `69b996890b3932de`|
