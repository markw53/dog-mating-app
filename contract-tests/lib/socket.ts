import { io, type Socket } from 'socket.io-client';
import { afterEach } from 'vitest';
import { API_URL } from './api.ts';

const open: Socket[] = [];

afterEach(() => {
  while (open.length) open.pop()!.disconnect();
});

/** Connects the way the mobile app does: websocket transport, JWT in `auth` */
export function connect(token: string | undefined, transports: ('websocket' | 'polling')[] = ['websocket']): Socket {
  const socket = io(API_URL, {
    transports,
    auth: token === undefined ? {} : { token },
    reconnection: false,
    forceNew: true,
    timeout: 5000,
  });
  open.push(socket);
  return socket;
}

export function connected(socket: Socket): Promise<void> {
  return new Promise((resolve, reject) => {
    if (socket.connected) return resolve();
    socket.once('connect', () => resolve());
    socket.once('connect_error', (err) => reject(err));
  });
}

export function connectError(socket: Socket): Promise<Error> {
  return new Promise((resolve, reject) => {
    socket.once('connect', () => reject(new Error('expected the connection to be refused')));
    socket.once('connect_error', (err) => resolve(err));
  });
}

export function nextEvent<T = any>(socket: Socket, event: string, timeoutMs = 3000): Promise<T> {
  return new Promise((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error(`no "${event}" event within ${timeoutMs}ms`)), timeoutMs);
    socket.once(event, (payload: T) => {
      clearTimeout(timer);
      resolve(payload);
    });
  });
}

/** Collects every `event` received, for asserting something did NOT arrive */
export function record<T = any>(socket: Socket, event: string): T[] {
  const seen: T[] = [];
  socket.on(event, (payload: T) => seen.push(payload));
  return seen;
}
