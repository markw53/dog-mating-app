// Global setup: gives every test file a running API and a database handle.
//
// Two modes:
//
// 1. Managed (default): starts a throwaway Postgres (embedded binaries, or
//    TEST_DATABASE_URL if set), applies the SQL migrations, then spawns the
//    server under test with SERVER_CMD and tears it all down afterwards.
//
// 2. External: set API_URL (plus DATABASE_URL and JWT_SECRET matching that
//    server) to run against a server you started yourself — handy when
//    iterating on a port with a file watcher.
//
// The suite talks to the server only over HTTP/WebSocket. It uses the database
// directly just for setup the API can't do (promoting an admin, linking a breed
// or issuing a reset token whose raw value is known), so it works unchanged
// against any implementation that shares the schema.

import { spawn, type ChildProcess } from 'node:child_process';
import { createWriteStream, mkdtempSync, readdirSync, readFileSync, rmSync, existsSync } from 'node:fs';
import { createServer } from 'node:net';
import { tmpdir } from 'node:os';
import path from 'node:path';
import pg from 'pg';
import type { TestProject } from 'vitest/node';

declare module 'vitest' {
  export interface ProvidedContext {
    apiUrl: string;
    databaseUrl: string;
    jwtSecret: string;
    frontendUrl: string;
  }
}

const ROOT = path.resolve(import.meta.dirname, '..');
const MIGRATIONS_DIR = path.resolve(
  ROOT,
  process.env.MIGRATIONS_DIR ?? '../backend/prisma/migrations',
);
const SERVER_LOG = path.join(ROOT, '.server.log');
const FRONTEND_URL = 'http://localhost:3000';

function freePort(): Promise<number> {
  return new Promise((resolve, reject) => {
    const srv = createServer();
    srv.unref();
    srv.on('error', reject);
    srv.listen(0, () => {
      const { port } = srv.address() as { port: number };
      srv.close(() => resolve(port));
    });
  });
}

async function waitForHealthy(url: string, child: ChildProcess | null, timeoutMs = 60_000) {
  const deadline = Date.now() + timeoutMs;
  let lastError: unknown;
  while (Date.now() < deadline) {
    if (child && child.exitCode !== null) {
      throw new Error(`Server exited early with code ${child.exitCode} — see ${SERVER_LOG}`);
    }
    try {
      const res = await fetch(url + '/');
      if (res.ok) return;
      lastError = new Error(`GET / returned ${res.status}`);
    } catch (err) {
      lastError = err;
    }
    await new Promise((r) => setTimeout(r, 250));
  }
  throw new Error(`Server at ${url} not healthy after ${timeoutMs}ms: ${String(lastError)} — see ${SERVER_LOG}`);
}

// Applies every migration.sql in directory order — the same order Prisma uses
async function migrate(databaseUrl: string) {
  const client = new pg.Client({ connectionString: databaseUrl });
  await client.connect();
  try {
    await client.query('DROP SCHEMA IF EXISTS public CASCADE; CREATE SCHEMA public;');
    const dirs = readdirSync(MIGRATIONS_DIR, { withFileTypes: true })
      .filter((d) => d.isDirectory())
      .map((d) => d.name)
      .sort();
    for (const dir of dirs) {
      const file = path.join(MIGRATIONS_DIR, dir, 'migration.sql');
      if (existsSync(file)) await client.query(readFileSync(file, 'utf8'));
    }
  } finally {
    await client.end();
  }
}

// Refuse to wipe anything that doesn't look like a disposable test database
function assertTestDatabase(url: string) {
  const name = new URL(url).pathname.replace(/^\//, '');
  if (!/test/i.test(name)) {
    throw new Error(
      `TEST_DATABASE_URL database name "${name}" must contain "test" — the suite drops and recreates its schema`,
    );
  }
}

export default async function setup(project: TestProject) {
  // ---- External mode -------------------------------------------------------
  if (process.env.API_URL) {
    const { API_URL, DATABASE_URL, JWT_SECRET } = process.env;
    if (!DATABASE_URL || !JWT_SECRET) {
      throw new Error('API_URL mode also needs DATABASE_URL and JWT_SECRET of the running server');
    }
    await waitForHealthy(API_URL, null, 10_000);
    project.provide('apiUrl', API_URL.replace(/\/$/, ''));
    project.provide('databaseUrl', DATABASE_URL);
    project.provide('jwtSecret', JWT_SECRET);
    project.provide('frontendUrl', process.env.FRONTEND_URL ?? FRONTEND_URL);
    return;
  }

  // ---- Managed mode --------------------------------------------------------
  const serverCmd = process.env.SERVER_CMD;
  if (!serverCmd) {
    throw new Error(
      'Set SERVER_CMD (and optionally SERVER_CWD) to the command that starts the API, ' +
        'or API_URL to use an already-running server. For the Node backend: npm run test:node',
    );
  }

  const cleanups: Array<() => Promise<void> | void> = [];
  const teardown = async () => {
    for (const fn of cleanups.reverse()) {
      try {
        await fn();
      } catch (err) {
        console.error('teardown step failed', err);
      }
    }
  };

  try {
    let databaseUrl = process.env.TEST_DATABASE_URL;

    if (databaseUrl) {
      assertTestDatabase(databaseUrl);
    } else {
      const { default: EmbeddedPostgres } = await import('embedded-postgres');
      const dataDir = mkdtempSync(path.join(tmpdir(), 'dogmate-contract-pg-'));
      const port = await freePort();
      const embedded = new EmbeddedPostgres({
        databaseDir: dataDir,
        user: 'postgres',
        password: 'postgres',
        port,
        persistent: false,
        onLog: () => {},
      });
      await embedded.initialise();
      await embedded.start();
      cleanups.push(async () => {
        await embedded.stop();
        rmSync(dataDir, { recursive: true, force: true });
      });
      await embedded.createDatabase('dogmate_test');
      databaseUrl = `postgresql://postgres:postgres@localhost:${port}/dogmate_test`;
    }

    await migrate(databaseUrl);

    const apiPort = await freePort();
    const jwtSecret = 'contract-test-secret-' + Math.random().toString(36).slice(2);
    const log = createWriteStream(SERVER_LOG);

    const child = spawn(serverCmd, {
      shell: true,
      cwd: process.env.SERVER_CWD ? path.resolve(ROOT, process.env.SERVER_CWD) : ROOT,
      env: {
        ...process.env,
        NODE_ENV: 'test',
        PORT: String(apiPort),
        DATABASE_URL: databaseUrl,
        JWT_SECRET: jwtSecret,
        FRONTEND_URL,
        LOG_LEVEL: process.env.LOG_LEVEL ?? 'warn',
        RUST_LOG: process.env.RUST_LOG ?? 'warn',
        // Explicitly blank every outbound integration. Set (even empty) env
        // vars also stop dotenv from filling them in from a local .env.
        SMTP_HOST: '',
        SMTP_USER: '',
        SMTP_PASS: '',
        ADMIN_EMAIL: '',
        DISCORD_WEBHOOK_URL: '',
        VAPID_PUBLIC_KEY: '',
        VAPID_PRIVATE_KEY: '',
        CLOUDINARY_CLOUD_NAME: '',
        CLOUDINARY_API_KEY: '',
        CLOUDINARY_API_SECRET: '',
      },
      stdio: ['ignore', 'pipe', 'pipe'],
      detached: true,
    });
    child.stdout!.pipe(log);
    child.stderr!.pipe(log);
    cleanups.push(
      () =>
        new Promise<void>((resolve) => {
          if (child.exitCode !== null) return resolve();
          child.once('exit', () => resolve());
          // Kill the whole process group — SERVER_CMD may be a shell wrapper
          try {
            process.kill(-child.pid!, 'SIGTERM');
          } catch {
            resolve();
          }
          setTimeout(() => {
            try {
              process.kill(-child.pid!, 'SIGKILL');
            } catch {}
            resolve();
          }, 5000).unref();
        }),
    );

    const apiUrl = `http://localhost:${apiPort}`;
    await waitForHealthy(apiUrl, child);

    project.provide('apiUrl', apiUrl);
    project.provide('databaseUrl', databaseUrl);
    project.provide('jwtSecret', jwtSecret);
    project.provide('frontendUrl', FRONTEND_URL);
  } catch (err) {
    await teardown();
    throw err;
  }

  return teardown;
}
