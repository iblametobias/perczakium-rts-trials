/**
 * Bump whenever the wire format or the simulation's behaviour changes, as the
 * initial state hash cannot tell two different `update`s apart
 */
export const PROTOCOL_VERSION = 2;
/** One team each */
export const MAX_PLAYERS = 4;

export const USAGE = `usage (page address):
  /                        single player
  /?host&players=<1-4>     play and relay through this server
  /?join                   join the game hosted on this server
  /?join=<host:port>       join the game hosted on another server`;

/**
 * Parses the page's query string. `server` is the `host:port` that served the
 * page. Returns `{type: 'Local' | 'Host' | 'Join', url, players}`
 */
export function parseArgs(query, server) {
  const params = new URLSearchParams(query);
  const seen = new Set();
  for (const [key] of params) {
    if (!['host', 'players', 'join', 'units'].includes(key)) {
      throw new Error(`unknown argument \`${key}\``);
    }
    if (seen.has(key)) throw new Error(`\`${key}\` given twice`);
    seen.add(key);
  }

  const relay = (address) => {
    if (!/^(\[[0-9a-fA-F:.]+\]|[A-Za-z0-9.-]+):\d{1,5}$/.test(address)) {
      throw new Error(`bad address \`${address}\`, expected host:port`);
    }
    return `ws://${address}/relay`;
  };

  const host = params.has('host');
  const players = params.get('players');
  const join = params.get('join');
  if (!host && players === null && join === null) return { type: 'Local' };
  if (host && players !== null && join === null) {
    const n = /^\d+$/.test(players) ? Number(players) : 0;
    if (n < 1 || n > MAX_PLAYERS) throw new Error(`players must be 1 to ${MAX_PLAYERS}`);
    return { type: 'Host', url: relay(server), players: n };
  }
  if (!host && players === null && join !== null) {
    return { type: 'Join', url: relay(join === '' ? server : join) };
  }
  throw new Error('use either host with players, or join');
}
