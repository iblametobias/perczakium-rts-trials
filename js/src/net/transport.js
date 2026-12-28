// WebSocket transport through the relay in `server.js`. A browser cannot listen
// or use UDP, so the host is a client of the relay too. No authentication,
// which is only fit for a trusted LAN.
//
// Host <-> relay frames: [op u8][client id u32 LE][payload]. Clients send and
// receive payloads as they are.

export const Op = Object.freeze({ Data: 0, Connected: 1, Disconnected: 2, Kick: 1 });

export function frame(op, client, payload = new Uint8Array(0)) {
  const data = new Uint8Array(5 + payload.length);
  data[0] = op;
  new DataView(data.buffer).setUint32(1, client, true);
  data.set(payload, 5);
  return data;
}

function open(url) {
  const socket = new WebSocket(url);
  socket.binaryType = 'arraybuffer';
  return socket;
}

const closeReason = (event) => event.reason || `connection closed, code ${event.code}`;

export class Server {
  events = [];
  /** Why the relay connection is gone, or null */
  failed = null;

  constructor(url) {
    this.url = url;
    this.socket = open(`${url}?role=host`);
    this.socket.onmessage = ({ data }) => {
      const bytes = new Uint8Array(data);
      if (bytes.length < 5) return;
      const id = new DataView(data).getUint32(1, true);
      if (bytes[0] === Op.Data) this.events.push({ type: 'Data', id, data: bytes.subarray(5) });
      else if (bytes[0] === Op.Connected) this.events.push({ type: 'Connected', id });
      else if (bytes[0] === Op.Disconnected) this.events.push({ type: 'Disconnected', id });
    };
    this.socket.onclose = (event) => (this.failed = closeReason(event));
  }

  address() {
    return this.url;
  }

  poll() {
    return this.events.splice(0);
  }

  send(client, data) {
    if (this.socket.readyState === WebSocket.OPEN) this.socket.send(frame(Op.Data, client, data));
  }

  disconnect(client) {
    if (this.socket.readyState === WebSocket.OPEN) this.socket.send(frame(Op.Kick, client));
  }

  close() {
    this.socket.close();
  }
}

export class Client {
  messages = [];
  failed = null;

  constructor(url) {
    this.socket = open(`${url}?role=join`);
    this.socket.onmessage = ({ data }) => this.messages.push(new Uint8Array(data));
    this.socket.onclose = (event) => (this.failed = closeReason(event));
  }

  isConnected() {
    return this.socket.readyState === WebSocket.OPEN;
  }

  /** Messages received; throws why the connection is gone once they ran out */
  poll() {
    // read first: what arrived just before the end still counts
    const messages = this.messages.splice(0);
    if (this.failed !== null && messages.length === 0) throw new Error(this.failed);
    return messages;
  }

  send(data) {
    if (this.isConnected()) this.socket.send(data);
  }

  close() {
    this.socket.close();
  }
}
