// Serves the game and relays multiplayer messages between the host's page and
// the others.
//
//   node server.js                    this machine only, port 5000
//   node server.js 0.0.0.0:5000       the whole LAN (no authentication!)
//
// Only a page opened on this machine may host; --any-host lifts that.
import http from 'node:http';
import fs from 'node:fs/promises';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { WebSocketServer } from 'ws';
import { MAX_MESSAGE } from './src/net/codec.js';
import { Op, frame } from './src/net/transport.js';

const ROOT = path.dirname(fileURLToPath(import.meta.url));
const TYPES = { '.html': 'text/html; charset=utf-8', '.js': 'text/javascript; charset=utf-8' };
const MAX_CLIENTS = 8;
/** A peer that vanishes silently is dropped after about 15 s */
const PING_EVERY = 5_000;
const MISSED_PINGS = 3;

const isLoopback = (address) => /^(::1$|127\.|::ffff:127\.)/.test(address ?? '');

async function serveFile(request, response) {
  const { pathname } = new URL(request.url, 'http://localhost');
  const name = pathname === '/' ? 'index.html' : pathname.slice(1);
  // only the page and the modules under src/
  const allowed = name === 'index.html' || /^src\/(?:[a-z_]+\/)*[a-z_]+\.js$/.test(name);
  if (!allowed) return response.writeHead(404).end('not found');
  try {
    const body = await fs.readFile(path.join(ROOT, name));
    response.writeHead(200, {
      'content-type': TYPES[path.extname(name)],
      'cache-control': 'no-cache',
    });
    response.end(body);
  } catch {
    response.writeHead(404).end('not found');
  }
}

export function startServer({ host = '127.0.0.1', port = 5000, anyHost = false } = {}) {
  const server = http.createServer(serveFile);
  const sockets = new WebSocketServer({ server, path: '/relay', maxPayload: MAX_MESSAGE + 5 });
  let hostSocket = null;
  let nextId = 1;
  const clients = new Map();

  const toHost = (op, id, payload) => hostSocket?.send(frame(op, id, payload));

  sockets.on('connection', (socket, request) => {
    socket.missed = 0;
    socket.on('pong', () => (socket.missed = 0));
    socket.on('error', () => socket.terminate());
    const role = new URL(request.url, 'http://localhost').searchParams.get('role');

    if (role === 'host') {
      if (!anyHost && !isLoopback(request.socket.remoteAddress)) {
        return socket.close(4000, 'only this machine may host');
      }
      if (hostSocket) return socket.close(4001, 'there is a host already');
      hostSocket = socket;
      socket.on('message', (data) => {
        if (data.length < 5) return;
        const client = clients.get(data.readUInt32LE(1));
        if (!client) return;
        if (data[0] === Op.Data) client.send(data.subarray(5));
        else if (data[0] === Op.Kick) client.close(4002, 'disconnected by the host');
      });
      socket.on('close', () => {
        hostSocket = null;
        for (const client of clients.values()) client.close(4003, 'the host left');
      });
    } else if (role === 'join') {
      if (!hostSocket) return socket.close(4004, 'nobody is hosting');
      if (clients.size >= MAX_CLIENTS) return socket.close(4005, 'the server is full');
      const id = nextId++;
      clients.set(id, socket);
      toHost(Op.Connected, id);
      socket.on('message', (data) => toHost(Op.Data, id, data));
      socket.on('close', () => {
        clients.delete(id);
        toHost(Op.Disconnected, id);
      });
    } else {
      socket.close(4006, 'unknown role');
    }
  });

  const heartbeat = setInterval(() => {
    for (const socket of sockets.clients) {
      if (++socket.missed > MISSED_PINGS) socket.terminate();
      else socket.ping();
    }
  }, PING_EVERY);

  return new Promise((resolve, reject) => {
    // `ws` re-emits the HTTP server's errors
    sockets.on('error', reject);
    server.listen(port, host, () => {
      const address = server.address();
      resolve({
        port: address.port,
        close() {
          clearInterval(heartbeat);
          for (const socket of sockets.clients) socket.terminate();
          sockets.close();
          server.closeAllConnections();
          server.close();
        },
      });
    });
  });
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? '').href) {
  const args = process.argv.slice(2);
  const anyHost = args.includes('--any-host');
  const address = args.find((a) => !a.startsWith('--')) ?? '127.0.0.1:5000';
  const match = /^\[?(.*?)\]?:(\d+)$/.exec(address);
  if (!match) {
    console.error('usage: node server.js [host:port] [--any-host]');
    process.exit(2);
  }
  const [, host, port] = match;
  const { port: bound } = await startServer({ host, port: Number(port), anyHost });
  console.log(`listening on ${host}:${bound}, open http://localhost:${bound}/`);
}
