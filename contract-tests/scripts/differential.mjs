// Differential check: runs the Node and Rust servers side by side on ONE
// database, writes data through each, and checks both return identical JSON
// for the same reads. Also checks passwords and login tokens work across both.
//
// Needs: backend built (npm --prefix ../backend run build) and the Rust debug
// binary (cargo build in ../backend-rs). Run: node scripts/differential.mjs
import { spawn } from 'node:child_process';
import { readdirSync, readFileSync } from 'node:fs';
import path from 'node:path';
import { isDeepStrictEqual } from 'node:util';
import { ROOT, RUST_BIN, check, finish, freePort, pg, startPostgres } from './lib.mjs';

const pgServer = await startPostgres();
await pgServer.createDatabase('diff_test');
const DATABASE_URL = pgServer.url('diff_test');
const client = new pg.Client({ connectionString: DATABASE_URL });
await client.connect();
const mig = path.join(ROOT, 'backend/prisma/migrations');
for (const d of readdirSync(mig, { withFileTypes: true }).filter((d) => d.isDirectory()).map((d) => d.name).sort()) {
  await client.query(readFileSync(path.join(mig, d, 'migration.sql'), 'utf8'));
}

const [nodePort, rustPort] = [await freePort(), await freePort()];
const env = {
  ...process.env, DATABASE_URL, JWT_SECRET: 'shared-secret', NODE_ENV: 'test', RUST_LOG: 'error',
  SMTP_HOST: '', VAPID_PUBLIC_KEY: '', VAPID_PRIVATE_KEY: '', DISCORD_WEBHOOK_URL: '',
};
const procs = [
  spawn('node', ['dist/server.js'], { cwd: path.join(ROOT, 'backend'), env: { ...env, PORT: String(nodePort) }, stdio: 'ignore' }),
  spawn(RUST_BIN, { env: { ...env, PORT: String(rustPort) }, stdio: 'ignore' }),
];
const NODE = `http://localhost:${nodePort}`, RUST = `http://localhost:${rustPort}`;
for (const base of [NODE, RUST]) {
  for (let i = 0; i < 100; i++) {
    try { if ((await fetch(base + '/')).ok) break; } catch {}
    await new Promise((r) => setTimeout(r, 100));
  }
}

let ip = 0;
async function call(base, method, p, { token, body } = {}) {
  const headers = { 'x-forwarded-for': `10.9.${Math.floor(++ip / 250)}.${ip % 250}` };
  if (token) headers.authorization = `Bearer ${token}`;
  if (body) headers['content-type'] = 'application/json';
  const res = await fetch(base + p, { method, headers, body: body ? JSON.stringify(body) : undefined });
  return { status: res.status, body: await res.json() };
}
async function same(label, method, p, opts) {
  const [a, b] = await Promise.all([call(NODE, method, p, opts), call(RUST, method, p, opts)]);
  check(`${label}: identical responses`, a.status === b.status && isDeepStrictEqual(a.body, b.body), { node: a, rust: b });
}

try {
  const n = await call(NODE, 'POST', '/api/auth/register', { body: { email: 'Node.User+x@Gmail.com', password: 'password123', firstName: 'Nora', lastName: 'Node', phone: '07700 900123' } });
  const r = await call(RUST, 'POST', '/api/auth/register', { body: { email: 'rust@example.com', password: 'password456', firstName: 'Rusty', lastName: 'Rust' } });
  check('Node registers', n.status === 201, n);
  check('Rust registers', r.status === 201, r);
  check('Rust logs in a Node-hashed password', (await call(RUST, 'POST', '/api/auth/login', { body: { email: 'nodeuser@gmail.com', password: 'password123' } })).status === 200);
  check('Node logs in a Rust-hashed password', (await call(NODE, 'POST', '/api/auth/login', { body: { email: 'rust@example.com', password: 'password456' } })).status === 200);
  check('Rust accepts a Node-issued token', (await call(RUST, 'GET', '/api/auth/me', { token: n.body.token })).status === 200);
  check('Node accepts a Rust-issued token', (await call(NODE, 'GET', '/api/auth/me', { token: r.body.token })).status === 200);

  const nodeTok = n.body.token, rustTok = r.body.token;
  await client.query(`UPDATE users SET role = 'ADMIN' WHERE email = 'rust@example.com'`);

  const dogBody = (name, extra = {}) => ({
    name, breed: 'Beagle', gender: 'female', dateOfBirth: '2021-06-01', weight: 12.5, color: 'Tri',
    description: 'A lovely beagle with a great nose.', city: 'Leeds', county: 'West Yorkshire',
    latitude: 53.8, longitude: -1.55, temperament: ['Friendly'], studFee: 0, ...extra,
  });
  const nd = (await call(NODE, 'POST', '/api/dogs', { token: nodeTok, body: dogBody('From Node', { vetName: 'Dr A' }) })).body.dog;
  const rd = (await call(RUST, 'POST', '/api/dogs', { token: rustTok, body: dogBody('From Rust', { gender: 'MALE', images: ['https://x/a.jpg'], mainImage: 'https://x/a.jpg' }) })).body.dog;
  await call(NODE, 'PUT', `/api/admin/dogs/${nd.id}/approve`, { token: rustTok });
  await call(RUST, 'PUT', `/api/admin/dogs/${rd.id}/approve`, { token: rustTok });
  await call(NODE, 'POST', '/api/reviews', { token: rustTok, body: { dogId: nd.id, rating: 4, comment: 'Very good dog' } });
  await call(RUST, 'POST', '/api/reviews', { token: nodeTok, body: { dogId: rd.id, rating: 5, comment: 'Excellent dog' } });
  await call(NODE, 'POST', `/api/favorites/${rd.id}`, { token: nodeTok });
  const convo = (await call(RUST, 'POST', '/api/messages/conversations', { token: nodeTok, body: { participantId: r.body.user.id, dogId: rd.id, initialMessage: 'Hello from Node user' } })).body.conversation;
  await call(NODE, 'POST', `/api/messages/conversations/${convo.id}/messages`, { token: rustTok, body: { content: 'Reply via Node', receiverId: n.body.user.id } });
  await client.query(`INSERT INTO breeds (id, name, slug, type, size, "searchKeywords", "updatedAt") VALUES ('b1', 'Beagle', 'beagle', 'Hound', 'Medium', '{scent}', now())`);
  await client.query(`UPDATE dogs SET "breedId" = 'b1'`);

  await same('dog detail (Node-written)', 'GET', `/api/dogs/${nd.id}`, { token: nodeTok });
  await same('dog detail (Rust-written)', 'GET', `/api/dogs/${rd.id}`, { token: rustTok });
  await same('browse', 'GET', '/api/dogs?breed=beag&limit=5');
  await same('my dogs', 'GET', '/api/dogs/my-dogs', { token: nodeTok });
  await same('me', 'GET', '/api/auth/me', { token: nodeTok });
  await same('reviews', 'GET', `/api/reviews/dog/${rd.id}`);
  await same('favourites', 'GET', '/api/favorites', { token: nodeTok });
  await same('favourite ids', 'GET', '/api/favorites/ids', { token: nodeTok });
  await same('conversations', 'GET', '/api/messages/conversations', { token: rustTok });
  await same('messages', 'GET', `/api/messages/conversations/${convo.id}/messages`, { token: nodeTok });
  await same('unread count', 'GET', '/api/messages/unread-count', { token: nodeTok });
  await same('matches', 'GET', `/api/matching/${rd.id}/matches?minScore=0`, { token: rustTok });
  await same('match stats', 'GET', `/api/matching/${rd.id}/stats`, { token: rustTok });
  await same('breeds', 'GET', '/api/breeds');
  await same('breed types', 'GET', '/api/breeds/types');
  await same('breed search', 'GET', '/api/breeds/search?q=SCENT');
  await same('breed by slug', 'GET', '/api/breeds/beagle');
  await same('admin users', 'GET', '/api/admin/users', { token: rustTok });
  await same('admin stats', 'GET', '/api/admin/stats', { token: rustTok });
  await same('pending (empty)', 'GET', '/api/admin/dogs/pending', { token: rustTok });
} finally {
  for (const p of procs) p.kill();
  await client.end();
  await pgServer.stop();
}
finish();
