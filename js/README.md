# RTS Trials in JavaScript

ES modules, a 2D canvas, no build step.

This is a port of a local version of the Rust game that is **not in this
repository**: uncommitted work on top of commit `b495863`, with combat, unit
types, formations, a minimap and multiplayer. The Rust code on `master` has
developed separately since then and behaves differently.

```
npm install
npm start          # http://localhost:5000/
npm test
node bin/benchmark.js suite
```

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
| `Ctrl` + `Right Click` | Attack-move: engage enemies on the way (`Shift` still queues) |
| `G` | Switch formations on or off for the orders that follow |
| `E` | Clear the queue and stop |
| `W`/`A`/`S`/`D`, arrows | Move the camera |
| Pointer at a screen edge | Move the camera (fullscreen only) |
| Mouse wheel | Zoom towards the cursor |
| `Left Click` / drag on the minimap | Move the camera there |
| `Right Click` on the minimap | Order to that place (`Shift` queues) |
| `F` / `F11` | Toggle fullscreen |
| `F1` | Cycle team targets (single player only) |
| `B` (hold) | Build walls under the cursor |
| `V` (hold) | Erase walls under the cursor |
| `Escape` | Stop and print profiler statistics to the browser console |

`Ctrl+W` closes the tab and a page cannot prevent it, so the browser asks first
while `Ctrl` is held. In fullscreen the browser may keep `Escape` for itself.

## Unit count

2500 per team by default. `?units=N` (1 to 10000) sets it: `?units=10000` is
what the ported Rust version spawns.

## Multiplayer

A browser can neither listen nor use UDP, so `server.js` relays WebSocket
messages. The hosting page still runs the host's side of the lockstep.

```
node server.js 0.0.0.0:5000
```

- Host, on the machine running the server: `http://localhost:5000/?host&players=2`
- Others: `http://<server address>:5000/?join`
- Everyone must use the same `units`.
- Open the host page before the others join: a page that finds no host gives up
  and has to be reloaded.

**LAN only.** There is no authentication or encryption. Anybody who reaches the
port can join. Only the server's own machine may host unless you pass
`--any-host`. Under WSL2 other machines also need the port forwarded from Windows.

## Same simulation as the ported Rust version

The simulation uses the same Q48.16 fixed point, entity ids, ordering and state
hash, so it matches that version bit for bit. `npm test` checks this against
two recorded digests: the Rust `REPLAY_DIGEST` and a 700 tick formation battle.
The final hashes in [BENCHMARK.md](BENCHMARK.md), 100 to 40000 units, also equal
those in the newest table of its `BENCHMARK.md`.

The two versions cannot play each other: the transports differ.

## Differences

- One thread. Flow fields, built on worker threads in Rust, are built a few per
  tick over the same three ticks, so they apply on the same tick.
- Much slower. In Node on the machine it was ported on: about 6 ms a tick at
  1600 units, 41 ms at 10000, 240 ms at 40000 on average, against a budget of
  50 ms (see [BENCHMARK.md](BENCHMARK.md)).
- A decoded entity id above 2^21 is rejected as a bad message.
