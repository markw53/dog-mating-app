import { beforeAll, describe, expect, it } from 'vitest';
import { get, put } from '../lib/api.ts';
import { createActiveDog, createDog, registerAdmin, registerUser, type TestUser } from '../lib/fixtures.ts';
import {
  ADMIN_USER_LIST_KEYS, DOG_KEYS, expectError, expectKeys, OWNER_ADMIN_KEYS, UNAUTHORIZED,
} from '../lib/shapes.ts';

let owner: TestUser;
let admin: TestUser;

beforeAll(async () => {
  [owner, admin] = await Promise.all([registerUser(), registerAdmin()]);
});

describe('admin access control', () => {
  it.each([
    ['GET', '/api/admin/dogs/pending'],
    ['PUT', '/api/admin/dogs/x/approve'],
    ['PUT', '/api/admin/dogs/x/reject'],
    ['GET', '/api/admin/users'],
    ['GET', '/api/admin/stats'],
  ])('%s %s needs a token, then the ADMIN role', async (method, path) => {
    const call = (token?: string) => (method === 'GET' ? get(path, { token }) : put(path, {}, { token }));
    expectError(await call(), 401, UNAUTHORIZED);
    expectError(await call(owner.token), 403, UNAUTHORIZED);
  });
});

describe('GET /api/admin/dogs/pending', () => {
  it('lists PENDING dogs newest first with minimal owner info', async () => {
    const a = await createDog(owner.token);
    const b = await createDog(owner.token);
    const live = await createActiveDog(owner.token, admin.token);

    const res = await get('/api/admin/dogs/pending', { token: admin.token });
    expect(res.status).toBe(200);
    expectKeys(res.body, ['success', 'dogs']);
    const ids = res.body.dogs.map((d: any) => d.id);
    expect(ids).not.toContain(live.id);
    expect(ids.indexOf(b.id)).toBeLessThan(ids.indexOf(a.id));
    expect(ids.indexOf(a.id)).toBeGreaterThanOrEqual(0);

    for (const dog of res.body.dogs) {
      expect(dog.status).toBe('PENDING');
      expectKeys(dog, [...DOG_KEYS, 'owner'], 'pending dog');
      expectKeys(dog.owner, OWNER_ADMIN_KEYS, 'pending dog owner');
    }
  });
});

describe('PUT /api/admin/dogs/:id/approve', () => {
  it('activates the listing and clears any rejection reason', async () => {
    const dog = await createDog(owner.token);
    await put(`/api/admin/dogs/${dog.id}/reject`, { reason: 'Needs photos' }, { token: admin.token });

    const res = await put(`/api/admin/dogs/${dog.id}/approve`, undefined, { token: admin.token });
    expect(res.status).toBe(200);
    expectKeys(res.body, ['success', 'dog']);
    // The bare dog row: no owner relation on this endpoint
    expectKeys(res.body.dog, DOG_KEYS, 'approved dog');
    expect(res.body.dog).toMatchObject({ id: dog.id, status: 'ACTIVE', rejectionReason: null });
  });

  // Current behaviour: an unknown id surfaces as a generic 500, not a 404
  it('fails with 500 for an unknown id', async () => {
    expectError(
      await put('/api/admin/dogs/cdoesnotexist0000000000000/approve', undefined, { token: admin.token }),
      500,
      'Failed to approve dog',
    );
  });
});

describe('PUT /api/admin/dogs/:id/reject', () => {
  it('deactivates the listing with a trimmed reason', async () => {
    const dog = await createDog(owner.token);
    const res = await put(`/api/admin/dogs/${dog.id}/reject`, { reason: '  Photos are blurry  ' }, { token: admin.token });
    expect(res.status).toBe(200);
    expectKeys(res.body, ['success', 'dog']);
    expectKeys(res.body.dog, DOG_KEYS, 'rejected dog');
    expect(res.body.dog).toMatchObject({ status: 'INACTIVE', rejectionReason: 'Photos are blurry' });
  });

  it('truncates reasons to 1000 characters', async () => {
    const dog = await createDog(owner.token);
    const res = await put(`/api/admin/dogs/${dog.id}/reject`, { reason: 'x'.repeat(1500) }, { token: admin.token });
    expect(res.body.dog.rejectionReason).toHaveLength(1000);
  });

  it('stores no reason when it is blank, missing or not a string', async () => {
    for (const body of [{ reason: '   ' }, {}, { reason: 42 }, undefined]) {
      const dog = await createDog(owner.token);
      const res = await put(`/api/admin/dogs/${dog.id}/reject`, body, { token: admin.token });
      expect(res.status).toBe(200);
      expect(res.body.dog).toMatchObject({ status: 'INACTIVE', rejectionReason: null });
    }
  });

  it('shows the rejection reason to the owner', async () => {
    const dog = await createDog(owner.token);
    await put(`/api/admin/dogs/${dog.id}/reject`, { reason: 'Add vaccination details' }, { token: admin.token });
    const mine = (await get('/api/dogs/my-dogs', { token: owner.token })).body.dogs.find((d: any) => d.id === dog.id);
    expect(mine).toMatchObject({ status: 'INACTIVE', rejectionReason: 'Add vaccination details' });
  });

  it('fails with 500 for an unknown id', async () => {
    expectError(
      await put('/api/admin/dogs/cdoesnotexist0000000000000/reject', {}, { token: admin.token }),
      500,
      'Failed to reject dog',
    );
  });
});

describe('GET /api/admin/users', () => {
  it('lists users newest first without sensitive fields', async () => {
    const newest = await registerUser({ phone: '07700900123' });
    const res = await get('/api/admin/users', { token: admin.token });
    expect(res.status).toBe(200);
    expectKeys(res.body, ['success', 'users']);
    expect(res.body.users[0]).toMatchObject({ id: newest.id, phone: '07700900123', role: 'USER' });
    expect(res.body.users.find((u: any) => u.id === admin.id).role).toBe('ADMIN');
    for (const u of res.body.users) expectKeys(u, ADMIN_USER_LIST_KEYS, 'user');
    expect(res.text).not.toMatch(/\$2[aby]\$/);
  });
});

describe('GET /api/admin/stats', () => {
  it('counts users and dogs by status', async () => {
    const before = (await get('/api/admin/stats', { token: admin.token })).body;
    expectKeys(before, ['success', 'stats']);
    expectKeys(before.stats, ['totalUsers', 'totalDogs', 'activeDogs', 'pendingDogs']);

    const u = await registerUser();
    await createDog(u.token);
    await createActiveDog(u.token, admin.token);

    const after = (await get('/api/admin/stats', { token: admin.token })).body.stats;
    expect(after).toEqual({
      totalUsers: before.stats.totalUsers + 1,
      totalDogs: before.stats.totalDogs + 2,
      activeDogs: before.stats.activeDogs + 1,
      pendingDogs: before.stats.pendingDogs + 1,
    });
  });
});
