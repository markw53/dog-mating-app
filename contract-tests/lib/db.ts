import pg from 'pg';
import { afterAll, inject } from 'vitest';

// Direct database access, used only for setup the public API can't do.
// Table and column names come from the Prisma schema (@@map'd tables,
// camelCase columns), so they must stay quoted.

const pool = new pg.Pool({ connectionString: inject('databaseUrl'), max: 3 });

afterAll(async () => {
  await pool.end();
});

export async function sql<T extends pg.QueryResultRow = any>(text: string, params: unknown[] = []) {
  const { rows } = await pool.query<T>(text, params);
  return rows;
}

export async function promoteToAdmin(userId: string) {
  await sql(`UPDATE users SET role = 'ADMIN' WHERE id = $1`, [userId]);
}

// Polls until `check` passes — for fire-and-forget server side effects
export async function eventually<T>(check: () => Promise<T>, timeoutMs = 3000): Promise<T> {
  const deadline = Date.now() + timeoutMs;
  let lastErr: unknown;
  while (Date.now() < deadline) {
    try {
      return await check();
    } catch (err) {
      lastErr = err;
      await new Promise((r) => setTimeout(r, 50));
    }
  }
  throw lastErr;
}
