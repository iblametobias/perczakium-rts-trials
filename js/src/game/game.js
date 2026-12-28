import { TICK_DT, s, mul, inWorldRange } from '../sim_math.js';
import { GameMap } from '../map.js';
import { Profiler } from '../profiler.js';
import { World, Kind } from './world.js';
import { UnitType, UNIT_STATS } from './units.js';
import { commandMethods } from './command.js';
import { orderMethods } from './orders.js';
import { flowMethods } from './flow.js';
import { formationMethods } from './formations.js';
import { combatMethods, Targets } from './combat.js';
import { physicsMethods, Bodies } from './physics.js';
import { determinismMethods } from './determinism.js';

export class Game {
  constructor(mapBorder) {
    if (!(inWorldRange(mapBorder) && mapBorder.x >= s(8) && mapBorder.y >= s(8))) {
      throw new Error('invalid world dimensions');
    }
    this.mapBorder = mapBorder;
    this.map = new GameMap(mapBorder);
    this.entities = new World();
    /** order id -> {destination, arrivalRadius, attack, formation}, ids ascending */
    this.orders = new Map();
    this.nextOrder = 0;
    /** order id -> FlowField */
    this.flows = new Map();
    /** order id -> entity of the block carrying out a formation order */
    this.formations = new Map();
    /** This tick's blocks for steering, by formation entity */
    this.frames = new Map();
    this.mapDirty = false;
    this.tick = 0;
    /** tick -> commands */
    this.commands = new Map();
    this.repathCursor = 0;
    /** Orders waiting for a new flow field */
    this.pending = [];
    this.batch = null;
    this.batches = 0;
    this.waits = 0;
    this.bodies = new Bodies(mapBorder);
    this.targets = new Targets(mapBorder);
    this.profilers = new Map(
      [
        'rebuild_spacial_grid', 'steer_and_integrate', 'resolve_collisions', 'flow_fields',
        'combat', 'formations',
      ].map((name) => [name, new Profiler()]),
    );
  }

  update() {
    this.tick++;
    this.applyCommands();
    this.storePreviousPositions();
    const active = this.sweepOrders();

    if (this.mapDirty) {
      this.mapDirty = false;
      this.rebuildFlowFields();
    } else {
      this.repath(active);
    }
    this.updateFlowFields();
    this.advanceTasks();
    this.updateFormations();
    // before the grid is built, so the dead never take part in movement
    this.measure('combat', () => this.combat());

    this.measure('rebuild_spacial_grid', () => this.rebuildSpatialGrid());
    this.measure('steer_and_integrate', () => this.steerAndIntegrate(TICK_DT));
    this.clampToMap();

    for (let i = 0; i < 2; i++) {
      this.measure('rebuild_spacial_grid', () => this.rebuildSpatialGrid());
      this.measure('resolve_collisions', () => this.resolveCollisions());
    }
    this.clampToMap();
  }

  currentTick() {
    return this.tick;
  }

  spawnTeam() {
    return this.entities.spawn(Kind.Team);
  }

  spawnUnit(position, team) {
    return this.spawnUnitOf(UnitType.Standard, position, team);
  }

  spawnUnitOf(type, position, team) {
    const { x, y } = position;
    if (
      !(inWorldRange(position) && x >= 0 && y >= 0 && x <= this.mapBorder.x && y <= this.mapBorder.y)
    ) {
      throw new Error('spawn outside map');
    }
    const stats = UNIT_STATS[type];
    const w = this.entities;
    const unit = w.spawn(Kind.Unit);
    const id = w.id(unit);
    w.px[id] = w.prevX[id] = x;
    w.py[id] = w.prevY[id] = y;
    w.mass[id] = stats.mass;
    w.radius[id] = stats.radius;
    w.health[id] = w.maxHealth[id] = stats.health;
    w.range[id] = stats.weapon.range;
    w.acquireRange[id] = stats.weapon.acquireRange;
    w.damage[id] = stats.weapon.damage;
    w.cooldown[id] = stats.weapon.cooldown;
    w.thrust[id] = mul(stats.resistance, stats.speed);
    w.drag[id] = stats.resistance;
    w.team[id] = team;
    return unit;
  }

  setTile(position, tile) {
    if (this.map.set(position, tile)) this.mapDirty = true;
  }

  measure(name, f) {
    const start = performance.now();
    f();
    this.profilers.get(name)?.recordTick(performance.now() - start);
  }

  takeProfilers() {
    const taken = this.profilers;
    this.profilers = new Map();
    return taken;
  }
}

Object.assign(
  Game.prototype,
  commandMethods,
  orderMethods,
  flowMethods,
  formationMethods,
  combatMethods,
  physicsMethods,
  determinismMethods,
);
