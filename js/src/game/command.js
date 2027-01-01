// State-changing player actions scheduled for a simulation tick.

export const Command = Object.freeze({
  /** `attack` is attack-move, `formation` marches as one block */
  order: (units, destination, { append = false, attack = false, formation = false } = {}) => ({
    type: 'Order', units, destination, append, attack, formation,
  }),
  clearOrders: (units) => ({ type: 'ClearOrders', units }),
  setTeamTask: (team, destination) => ({ type: 'SetTeamTask', team, destination }),
  clearTeamTask: (team) => ({ type: 'ClearTeamTask', team }),
  setTile: (position, tile) => ({ type: 'SetTile', position, tile }),
});

export class CommandTickError extends Error {
  constructor(currentTick, commandTick) {
    super(`command tick ${commandTick} must be later than current tick ${currentTick}`);
    this.currentTick = currentTick;
    this.commandTick = commandTick;
  }
}

/** Unit lists sorted and without repeats */
function canonicalize(command) {
  if (command.type !== 'Order' && command.type !== 'ClearOrders') return command;
  return { ...command, units: [...new Set(command.units)].sort((a, b) => a - b) };
}

export const commandMethods = {
  /** Queue a command for a future tick. Commands execute in insertion order. */
  queueCommand(tick, command) {
    if (tick <= this.tick) throw new CommandTickError(this.tick, tick);
    let queued = this.commands.get(tick);
    if (!queued) this.commands.set(tick, (queued = []));
    queued.push(canonicalize(command));
  },

  queueNextCommand(command) {
    this.queueCommand(this.tick + 1, command);
  },

  applyCommands() {
    const commands = this.commands.get(this.tick);
    if (!commands) return;
    this.commands.delete(this.tick);
    for (const c of commands) {
      switch (c.type) {
        case 'Order':
          this.issue(c.units, c.destination, c.append, c.attack, c.formation);
          break;
        case 'ClearOrders':
          this.clearOrders(c.units);
          break;
        case 'SetTeamTask':
          this.setTask(c.destination, c.team);
          break;
        case 'ClearTeamTask':
          this.unsetTask(c.team);
          break;
        case 'SetTile':
          this.setTile(c.position, c.tile);
          break;
      }
    }
  },
};
