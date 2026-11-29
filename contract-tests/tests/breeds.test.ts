import { beforeAll, describe, expect, it } from 'vitest';
import { get } from '../lib/api.ts';
import { sql } from '../lib/db.ts';
import { createActiveDog, createDog, registerAdmin, registerUser, uid } from '../lib/fixtures.ts';
import { BREED_DOG_KEYS, BREED_KEYS, expectError, expectIsoDate, expectKeys } from '../lib/shapes.ts';

// Breeds are imported by a script, not the API, so they're seeded directly.
// Type names are unique to the run to isolate counts from other data.
const run = uid();
const TYPE_A = `Gundog${run}`;
const TYPE_B = `Toy${run}`;

async function seedBreed(b: { name: string; type: string; size?: string; temperament?: string; kc?: string; keywords?: string[] }) {
  const slug = b.name.toLowerCase().replace(/[^a-z0-9]+/g, '-');
  await sql(
    `INSERT INTO breeds (id, name, slug, type, size, temperament, "kennelClubCategory", "searchKeywords", "updatedAt")
     VALUES ($1, $2, $3, $4, $5, $6, $7, $8, now())`,
    [`cbreed${uid()}`, b.name, slug, b.type, b.size ?? null, b.temperament ?? null, b.kc ?? null, b.keywords ?? []],
  );
  return slug;
}

let slugs: Record<string, string>;

beforeAll(async () => {
  slugs = {
    alpha: await seedBreed({ name: `Alpha Spaniel ${run}`, type: TYPE_A, size: 'Medium', temperament: 'Affectionate, eager', kc: 'Gundog', keywords: [`zzkw${run}`] }),
    bravo: await seedBreed({ name: `Bravo Pointer ${run}`, type: TYPE_A, size: 'Large' }),
    charlie: await seedBreed({ name: `Charlie Terrier ${run}`, type: TYPE_B, size: 'Small' }),
    delta: await seedBreed({ name: `Delta Hound ${run}`, type: TYPE_B }),
  };
});

describe('GET /api/breeds', () => {
  it('lists breeds with pagination metadata', async () => {
    const res = await get(`/api/breeds?type=${TYPE_A}`);
    expect(res.status).toBe(200);
    expectKeys(res.body, ['success', 'data', 'pagination']);
    expect(res.body.pagination).toEqual({ page: 1, limit: 50, total: 2, totalPages: 1 });
    expect(res.body.data.map((b: any) => b.slug)).toEqual([slugs.alpha, slugs.bravo]);

    const breed = res.body.data[0];
    expectKeys(breed, BREED_KEYS, 'breed');
    expect(breed).toMatchObject({
      name: `Alpha Spaniel ${run}`, type: TYPE_A, size: 'Medium', color: 'Various',
      height: null, weight: null, longevity: null, healthProblems: null, imageUrl: null,
      officialLink: null, kennelClubCategory: 'Gundog', exerciseNeeds: null, grooming: null,
      temperament: 'Affectionate, eager', goodWithChildren: null, searchKeywords: [`zzkw${run}`],
    });
    expectIsoDate(breed.createdAt);
  });

  it('filters by exact type; "all" means no filter', async () => {
    expect((await get(`/api/breeds?type=${TYPE_A.toLowerCase()}`)).body.pagination.total).toBe(0);
    const all = await get('/api/breeds?type=all&limit=300');
    expect(all.body.pagination.total).toBeGreaterThanOrEqual(4);
  });

  it('filters by size, case-insensitive substring', async () => {
    const res = await get(`/api/breeds?type=${TYPE_B}&size=sma`);
    expect(res.body.data.map((b: any) => b.slug)).toEqual([slugs.charlie]);
  });

  it('sorts by an allow-listed field, falling back to name', async () => {
    const desc = await get(`/api/breeds?type=${TYPE_A}&order=desc`);
    expect(desc.body.data.map((b: any) => b.slug)).toEqual([slugs.bravo, slugs.alpha]);

    const bySize = await get(`/api/breeds?type=${TYPE_A}&sortBy=size&order=desc`);
    expect(bySize.body.data.map((b: any) => b.size)).toEqual(['Medium', 'Large']);

    const bogus = await get(`/api/breeds?type=${TYPE_A}&sortBy=password&order=desc`);
    expect(bogus.status).toBe(200);
    expect(bogus.body.data.map((b: any) => b.slug)).toEqual([slugs.bravo, slugs.alpha]);
  });

  it('paginates with limit capped at 300', async () => {
    const p2 = await get(`/api/breeds?type=${TYPE_A}&limit=1&page=2`);
    expect(p2.body.pagination).toEqual({ page: 2, limit: 1, total: 2, totalPages: 2 });
    expect(p2.body.data.map((b: any) => b.slug)).toEqual([slugs.bravo]);

    expect((await get('/api/breeds?limit=5000')).body.pagination.limit).toBe(300);
  });
});

describe('GET /api/breeds/types', () => {
  it('counts breeds per type and per size, omitting null sizes', async () => {
    const res = await get('/api/breeds/types');
    expect(res.status).toBe(200);
    expectKeys(res.body, ['success', 'data']);
    expectKeys(res.body.data, ['types', 'sizes']);

    expect(res.body.data.types).toContainEqual({ name: TYPE_A, count: 2 });
    expect(res.body.data.types).toContainEqual({ name: TYPE_B, count: 2 });
    for (const t of res.body.data.types) expectKeys(t, ['name', 'count']);

    const typeNames = res.body.data.types.map((t: any) => t.name);
    expect(typeNames).toEqual([...typeNames].sort());

    const sizeNames = res.body.data.sizes.map((s: any) => s.name);
    expect(sizeNames).not.toContain(null);
    expect(sizeNames).toEqual(expect.arrayContaining(['Small', 'Medium', 'Large']));
  });

  it('is not shadowed by the :slug route', async () => {
    expect((await get('/api/breeds/types')).body.success).toBe(true);
  });
});

describe('GET /api/breeds/search', () => {
  it('matches name, type, KC category and temperament case-insensitively', async () => {
    const byName = await get(`/api/breeds/search?q=${encodeURIComponent(`charlie terrier ${run}`)}`);
    expect(byName.status).toBe(200);
    expectKeys(byName.body, ['success', 'data', 'total']);
    expect(byName.body.data.map((b: any) => b.slug)).toEqual([slugs.charlie]);
    expect(byName.body.total).toBe(1);
    expectKeys(byName.body.data[0], BREED_KEYS);

    const byType = await get(`/api/breeds/search?q=${TYPE_A.toUpperCase()}`);
    expect(byType.body.data.map((b: any) => b.slug)).toEqual([slugs.alpha, slugs.bravo]);
  });

  it('matches exact search keywords (lowercased)', async () => {
    const res = await get(`/api/breeds/search?q=ZZKW${run.toUpperCase()}`);
    expect(res.body.data.map((b: any) => b.slug)).toEqual([slugs.alpha]);
  });

  it('caps results at 50', async () => {
    const res = await get(`/api/breeds/search?q=${run}&limit=1`);
    expect(res.body.data).toHaveLength(1);
    expect((await get(`/api/breeds/search?q=${run}&limit=500`)).body.data.length).toBeLessThanOrEqual(50);
  });

  it('requires a query', async () => {
    expectError(await get('/api/breeds/search'), 400, 'Search query is required');
    expectError(await get('/api/breeds/search?q=%20%20'), 400, 'Search query is required');
  });
});

describe('GET /api/breeds/:slug', () => {
  it('returns the breed with up to 10 of its ACTIVE dogs', async () => {
    const [owner, admin] = await Promise.all([registerUser(), registerAdmin()]);
    const active = await createActiveDog(owner.token, admin.token);
    const pending = await createDog(owner.token);
    const [{ id: breedId }] = await sql(`SELECT id FROM breeds WHERE slug = $1`, [slugs.delta]);
    await sql(`UPDATE dogs SET "breedId" = $1 WHERE id = ANY($2)`, [breedId, [active.id, pending.id]]);

    const res = await get(`/api/breeds/${slugs.delta}`);
    expect(res.status).toBe(200);
    expectKeys(res.body, ['success', 'data']);
    expectKeys(res.body.data, [...BREED_KEYS, 'dogs'], 'breed');
    expect(res.body.data.dogs).toHaveLength(1);
    expectKeys(res.body.data.dogs[0], BREED_DOG_KEYS, 'breed.dogs[0]');
    expect(res.body.data.dogs[0]).toMatchObject({ id: active.id, gender: 'MALE', age: 3, available: true });
  });

  it('returns an empty dogs list for a breed with no listings', async () => {
    const res = await get(`/api/breeds/${slugs.bravo}`);
    expect(res.body.data.dogs).toEqual([]);
  });

  it('404s for an unknown slug', async () => {
    expectError(await get(`/api/breeds/no-such-breed-${run}`), 404, 'Breed not found');
  });
});
