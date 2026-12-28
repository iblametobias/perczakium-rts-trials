// The one place that says how the unit types differ. Radii are limited by the
// collision grid (see physics.js). No speed exceeds one radius per tick.
//
// `resistance` is drag per unit of speed, mass * ln(20) / t, where t is the
// time to reach 95% of top speed. Thrust is speed times resistance.
import { s } from '../sim_math.js';

export const UnitType = Object.freeze({ Light: 'Light', Standard: 'Standard', Heavy: 'Heavy' });
export const UNIT_TYPES = Object.freeze([UnitType.Light, UnitType.Standard, UnitType.Heavy]);

export const UNIT_STATS = Object.freeze({
  // t = 0.35 s: nimble
  Light: Object.freeze({
    radius: s(1.2), mass: s(0.5), speed: s(24), resistance: s(4.279617533648556), health: 60,
    weapon: Object.freeze({ range: s(16), acquireRange: s(40), damage: 6, cooldown: 8 }),
  }),
  // t = 0.5 s
  Standard: Object.freeze({
    radius: s(1.6), mass: s(1), speed: s(20), resistance: s(5.991464547107982), health: 100,
    weapon: Object.freeze({ range: s(20), acquireRange: s(40), damage: 10, cooldown: 10 }),
  }),
  // t = 0.8 s: sluggish to start and to stop
  Heavy: Object.freeze({
    radius: s(2.0), mass: s(2.5), speed: s(12), resistance: s(9.3616633548606), health: 250,
    weapon: Object.freeze({ range: s(24), acquireRange: s(44), damage: 30, cooldown: 20 }),
  }),
});
