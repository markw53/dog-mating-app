import { beforeAll, describe, expect, it } from 'vitest';
import { get, post, put } from '../lib/api.ts';
import { createActiveDog, createDog, registerAdmin, registerUser, type TestUser } from '../lib/fixtures.ts';
import { expectError, expectKeys, FAVORITE_CARD_KEYS, OWNER_CARD_KEYS, UNAUTHORIZED } from '../lib/shapes.ts';

let owner: TestUser;
let admin: TestUser;

beforeAll(async () => {
  [owner, admin] = await Promise.all([registerUser(), registerAdmin()]);
});

describe('POST /api/favorites/:dogId (toggle)', () => {
  it('saves then unsaves, returning the new state and count', async () => {
    const fan = await registerUser();
    const fan2 = await registerUser();
    const dog = await createActiveDog(owner.token, admin.token);

    const saved = await post(`/api/favorites/${dog.id}`, undefined, { token: fan.token });
    expect(saved.status).toBe(200);
    expect(saved.body).toEqual({ success: true, favorited: true, count: 1 });

    expect((await post(`/api/favorites/${dog.id}`, undefined, { token: fan2.token })).body)
      .toEqual({ success: true, favorited: true, count: 2 });

    expect((await post(`/api/favorites/${dog.id}`, undefined, { token: fan.token })).body)
      .toEqual({ success: true, favorited: false, count: 1 });
  });

  it('keeps the dog.favorites counter in sync', async () => {
    const fan = await registerUser();
    const dog = await createActiveDog(owner.token, admin.token);
    await post(`/api/favorites/${dog.id}`, undefined, { token: fan.token });
    expect((await get(`/api/dogs/${dog.id}`)).body.dog.favorites).toBe(1);
  });

  it('allows owners to save their own dog', async () => {
    const dog = await createActiveDog(owner.token, admin.token);
    expect((await post(`/api/favorites/${dog.id}`, undefined, { token: owner.token })).body.favorited).toBe(true);
  });

  it('404s for non-ACTIVE or unknown dogs', async () => {
    const fan = await registerUser();
    const pending = await createDog(owner.token);
    expectError(await post(`/api/favorites/${pending.id}`, undefined, { token: fan.token }), 404, 'Dog not found');
    expectError(await post('/api/favorites/cdoesnotexist0000000000000', undefined, { token: fan.token }), 404, 'Dog not found');
  });

  it('requires authentication', async () => {
    expectError(await post('/api/favorites/anything'), 401, UNAUTHORIZED);
  });
});

describe('GET /api/favorites', () => {
  it('lists saved ACTIVE dogs as cards, most recently saved first', async () => {
    const fan = await registerUser();
    const a = await createActiveDog(owner.token, admin.token);
    const b = await createActiveDog(owner.token, admin.token);
    const c = await createActiveDog(owner.token, admin.token);
    for (const d of [b, a, c]) await post(`/api/favorites/${d.id}`, undefined, { token: fan.token });

    const res = await get('/api/favorites', { token: fan.token });
    expect(res.status).toBe(200);
    expectKeys(res.body, ['success', 'dogs', 'total']);
    expect(res.body.dogs.map((d: any) => d.id)).toEqual([c.id, a.id, b.id]);
    expect(res.body.total).toBe(3);
    for (const dog of res.body.dogs) {
      expectKeys(dog, FAVORITE_CARD_KEYS, 'favourite card');
      expectKeys(dog.owner, OWNER_CARD_KEYS, 'favourite card owner');
    }
  });

  it('drops saved dogs that are no longer ACTIVE from the list (but keeps their ids)', async () => {
    const fan = await registerUser();
    const dog = await createActiveDog(owner.token, admin.token);
    await post(`/api/favorites/${dog.id}`, undefined, { token: fan.token });
    await put(`/api/admin/dogs/${dog.id}/reject`, {}, { token: admin.token });

    const res = await get('/api/favorites', { token: fan.token });
    expect(res.body).toEqual({ success: true, dogs: [], total: 0 });
    expect((await get('/api/favorites/ids', { token: fan.token })).body.ids).toEqual([dog.id]);
  });

  it('is empty for a new user', async () => {
    const fan = await registerUser();
    expect((await get('/api/favorites', { token: fan.token })).body).toEqual({ success: true, dogs: [], total: 0 });
  });

  it('requires authentication', async () => {
    expectError(await get('/api/favorites'), 401, UNAUTHORIZED);
  });
});

describe('GET /api/favorites/ids', () => {
  it("returns just the caller's saved dog ids", async () => {
    const fan = await registerUser();
    const someoneElse = await registerUser();
    const a = await createActiveDog(owner.token, admin.token);
    const b = await createActiveDog(owner.token, admin.token);
    await post(`/api/favorites/${a.id}`, undefined, { token: fan.token });
    await post(`/api/favorites/${b.id}`, undefined, { token: fan.token });
    await post(`/api/favorites/${b.id}`, undefined, { token: someoneElse.token });

    const res = await get('/api/favorites/ids', { token: fan.token });
    expect(res.status).toBe(200);
    expectKeys(res.body, ['success', 'ids']);
    expect([...res.body.ids].sort()).toEqual([a.id, b.id].sort());
  });

  it('requires authentication', async () => {
    expectError(await get('/api/favorites/ids'), 401, UNAUTHORIZED);
  });
});
