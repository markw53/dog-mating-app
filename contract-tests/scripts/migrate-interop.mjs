// Checks `dogmate-api migrate` is interchangeable with `prisma migrate deploy`
// in both directions, and that a failing migration rolls back cleanly and is
// retried on the next run.
//
// Needs: backend dependencies installed (for npx prisma) and the Rust debug
// binary. Run: node scripts/migrate-interop.mjs
// (Builds two extra test binaries into a temp target dir for the failure case.)
import { cpSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { ROOT, RUST_BIN, check, finish, query, run, startPostgres } from './lib.mjs';

const pgServer = await startPostgres();
const url = pgServer.url;
const backend = path.join(ROOT, 'backend');
const migrate = (bin, name) => run(`"${bin}" migrate`, { env: { DATABASE_URL: url(name), RUST_LOG: 'info' } });
const prisma = (args, name) => run(`npx prisma ${args}`, { cwd: backend, env: { DATABASE_URL: url(name) } });
const ledger = (name) =>
  query(url(name), `SELECT migration_name, checksum, applied_steps_count AS steps, finished_at IS NOT NULL AS finished,
                     rolled_back_at IS NOT NULL AS rolled_back FROM _prisma_migrations ORDER BY started_at`);
const work = mkdtempSync(path.join(tmpdir(), 'dogmate-migrate-'));

try {
  // ---- Rust first, then Prisma ----
  await pgServer.createDatabase('rust_first');
  const r1 = migrate(RUST_BIN, 'rust_first');
  check('Rust applies all migrations to a fresh DB', r1.ok && /Migrations complete/.test(r1.out), r1.out);
  const p1 = prisma('migrate deploy', 'rust_first');
  check('Prisma then finds nothing to apply', p1.ok && /No pending migrations to apply/.test(p1.out), p1.out);
  const s1 = prisma('migrate status', 'rust_first');
  check('Prisma reports the schema up to date', s1.ok && /Database schema is up to date/.test(s1.out), s1.out);
  await pgServer.createDatabase('shadow');
  const d1 = run(
    `npx prisma migrate diff --from-migrations prisma/migrations --to-url "${url('rust_first')}" --shadow-database-url "${url('shadow')}" --exit-code`,
    { cwd: backend, env: { DATABASE_URL: url('rust_first') } },
  );
  check('Schema has no drift from the migration files', d1.ok && /No difference detected/.test(d1.out), d1.out);

  // ---- Prisma first, then Rust (twice) ----
  await pgServer.createDatabase('prisma_first');
  prisma('migrate deploy', 'prisma_first');
  const before = await ledger('prisma_first');
  const r2 = migrate(RUST_BIN, 'prisma_first');
  const r3 = migrate(RUST_BIN, 'prisma_first');
  check('Rust is a no-op after Prisma (checksums match)', r2.ok && /No pending migrations/.test(r2.out) && !/modified|missing/.test(r2.out), r2.out);
  check('…and on a second run', r3.ok && /No pending migrations/.test(r3.out), r3.out);
  check('Ledger untouched by Rust', JSON.stringify(before) === JSON.stringify(await ledger('prisma_first')));
  const a = (await ledger('rust_first')).map((x) => [x.migration_name, x.checksum, x.steps]);
  const b = before.map((x) => [x.migration_name, x.checksum, x.steps]);
  check('Rust writes the same ledger rows as Prisma', JSON.stringify(a) === JSON.stringify(b), { a, b });

  // ---- A broken migration rolls back and is retried ----
  const migs = path.join(work, 'migrations');
  cpSync(path.join(backend, 'prisma/migrations'), migs, { recursive: true });
  mkdirSync(path.join(migs, '20991231000000_broken'));
  const file = path.join(migs, '20991231000000_broken/migration.sql');
  const target = path.join(work, 'target');
  const build = (dest) => {
    const res = run(`cargo build && cp "${target}/debug/dogmate-api" "${dest}"`, {
      cwd: path.join(ROOT, 'backend-rs'),
      env: { MIGRATIONS_DIR: migs, CARGO_TARGET_DIR: target },
    });
    if (!res.ok) throw new Error(res.out);
  };
  writeFileSync(file, 'ALTER TABLE "dogs" ADD COLUMN "nickname" TEXT;\nALTER TABLE "no_such_table" ADD COLUMN "x" TEXT;\n');
  build(path.join(work, 'api-broken'));
  writeFileSync(file, 'ALTER TABLE "dogs" ADD COLUMN "nickname" TEXT;\n');
  build(path.join(work, 'api-fixed'));

  await pgServer.createDatabase('failure');
  const hasNickname = async () =>
    (await query(url('failure'), `SELECT 1 FROM information_schema.columns WHERE table_name = 'dogs' AND column_name = 'nickname'`)).length > 0;
  const f1 = migrate(path.join(work, 'api-broken'), 'failure');
  check('Broken migration makes the command fail', !f1.ok && /20991231000000_broken.*failed and was rolled back/.test(f1.out), f1.out);
  check('Its first statement was rolled back too', !(await hasNickname()));
  const rows = await query(url('failure'), `SELECT finished_at IS NOT NULL AS finished, rolled_back_at IS NOT NULL AS rolled_back, logs FROM _prisma_migrations WHERE migration_name LIKE '2099%'`);
  check('Ledger marks it rolled back, with the error logged', rows.length === 1 && !rows[0].finished && rows[0].rolled_back && /no_such_table/.test(rows[0].logs), rows);
  const f2 = migrate(path.join(work, 'api-fixed'), 'failure');
  check('After fixing the file, the next run applies it', f2.ok && /applied=1/.test(f2.out) && (await hasNickname()), f2.out);
  const f3 = migrate(path.join(work, 'api-fixed'), 'failure');
  check('Then nothing is pending', f3.ok && /No pending migrations/.test(f3.out), f3.out);
} finally {
  await pgServer.stop();
  rmSync(work, { recursive: true, force: true });
}
finish();
