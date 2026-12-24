// Shared helpers for the one-off verification scripts in this folder.
import { execSync } from 'node:child_process';
import { mkdtempSync, rmSync } from 'node:fs';
import { createServer } from 'node:net';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import pg from 'pg';
import EmbeddedPostgres from 'embedded-postgres';

export const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
export const RUST_BIN = process.env.RUST_BIN ?? path.join(ROOT, 'backend-rs/target/debug/dogmate-api');
export { pg };

export function freePort() {
  return new Promise((resolve, reject) => {
    const srv = createServer();
    srv.on('error', reject);
    srv.listen(0, () => {
      const { port } = srv.address();
      srv.close(() => resolve(port));
    });
  });
}

/** Starts a throwaway Postgres; returns { url(name), createDatabase(name), stop() } */
export async function startPostgres() {
  const dir = mkdtempSync(path.join(tmpdir(), 'dogmate-verify-pg-'));
  const port = await freePort();
  const db = new EmbeddedPostgres({ databaseDir: dir, user: 'postgres', password: 'postgres', port, persistent: false, onLog: () => {} });
  await db.initialise();
  await db.start();
  return {
    url: (name) => `postgresql://postgres:postgres@localhost:${port}/${name}`,
    createDatabase: (name) => db.createDatabase(name),
    stop: async () => {
      await db.stop();
      rmSync(dir, { recursive: true, force: true });
    },
  };
}

/** Runs a shell command, never throwing; returns { ok, out } with stdout+stderr */
export function run(cmd, { cwd = ROOT, env = {} } = {}) {
  try {
    const out = execSync(cmd, { cwd, env: { ...process.env, ...env }, encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'] });
    return { ok: true, out };
  } catch (e) {
    return { ok: false, out: `${e.stdout ?? ''}${e.stderr ?? ''}` };
  }
}

export async function query(url, sql, params = []) {
  const c = new pg.Client({ connectionString: url });
  await c.connect();
  try {
    return (await c.query(sql, params)).rows;
  } finally {
    await c.end();
  }
}

let failures = 0;
export function check(label, ok, detail) {
  console.log(`${ok ? 'PASS' : 'FAIL'}  ${label}`);
  if (!ok) {
    failures++;
    if (detail !== undefined) console.log(typeof detail === 'string' ? detail : JSON.stringify(detail, null, 2).slice(0, 3000));
  }
}

export function finish() {
  console.log(failures ? `\n${failures} FAILED` : '\nAll checks passed');
  process.exitCode = failures ? 1 : 0;
}
