import { beforeAll, describe, expect, it } from 'vitest';
import { del, get, post, put } from '../lib/api.ts';
import { eventually, sql } from '../lib/db.ts';
import {
  approveDog, createActiveDog, createDog, dobForAge, dogPayload, LONDON,
  registerAdmin, registerUser, uid, type TestUser,
} from '../lib/fixtures.ts';
import {
  DOG_CARD_KEYS, DOG_KEYS, expectBareError, expectError, expectIsoDate, expectKeys,
  expectValidationError, ID, OWNER_CARD_KEYS, OWNER_DETAIL_KEYS, OWNER_ON_CREATE_KEYS,
  OWNER_STD_KEYS, UNAUTHORIZED,
} from '../lib/shapes.ts';

let owner: TestUser;
let other: TestUser;
let admin: TestUser;

beforeAll(async () => {
  [owner, other, admin] = await Promise.all([registerUser(), registerUser(), registerAdmin()]);
});

describe('POST /api/dogs', () => {
  it('creates a PENDING listing and returns every column', async () => {
    const res = await post(
      '/api/dogs',
      dogPayload({
        name: 'Biscuit',
        gender: 'female',
        dateOfBirth: '2022-01-15',
        weight: 24.5,
        temperament: ['Friendly', 'Calm'],
        studFee: 500,
        vaccinated: true,
      }),
      { token: owner.token },
    );

    expect(res.status, res.text).toBe(201);
    expectKeys(res.body, ['success', 'dog']);
    const dog = res.body.dog;
    expectKeys(dog, [...DOG_KEYS, 'owner'], 'dog');
    expectKeys(dog.owner, OWNER_ON_CREATE_KEYS, 'dog.owner');

    expect(dog.id).toMatch(ID);
    expect(dog).toMatchObject({
      name: 'Biscuit',
      breed: 'Labrador Retriever',
      gender: 'FEMALE',
      dateOfBirth: '2022-01-15T00:00:00.000Z',
      weight: 24.5,
      color: 'Yellow',
      images: [],
      mainImage: null,
      breedId: null,
      vaccinated: true,
      neutered: false,
      vetName: null,
      vetContact: null,
      medicalHistory: null,
      registered: false,
      registrationNumber: null,
      registry: null,
      sire: null,
      dam: null,
      available: true,
      studFee: 500,
      studFeeNegotiable: false,
      previousLitters: 0,
      temperament: ['Friendly', 'Calm'],
      address: null,
      city: 'London',
      county: 'Greater London',
      postcode: null,
      country: 'UK',
      latitude: LONDON.latitude,
      longitude: LONDON.longitude,
      status: 'PENDING',
      rejectionReason: null,
      views: 0,
      favorites: 0,
      ownerId: owner.id,
    });
    expect(dog.owner).toEqual({
      id: owner.id, firstName: 'Test', lastName: 'User', email: owner.email, avatar: null,
    });
    expectIsoDate(dog.createdAt);
    expectIsoDate(dog.updatedAt);
  });

  it('derives age in whole years from dateOfBirth', async () => {
    expect((await createDog(owner.token, { dateOfBirth: dobForAge(4) })).age).toBe(4);
    expect((await createDog(owner.token, { dateOfBirth: dobForAge(0) })).age).toBe(0);
  });

  it('accepts numeric fields sent as strings (multipart-style forms)', async () => {
    const dog = await createDog(owner.token, {
      weight: '12.5', studFee: '250', previousLitters: '2', latitude: '53.48', longitude: '-2.24',
    });
    expect(dog).toMatchObject({ weight: 12.5, studFee: 250, previousLitters: 2, latitude: 53.48, longitude: -2.24 });
  });

  it('ignores a client-supplied status and owner', async () => {
    const dog = await createDog(owner.token, { status: 'ACTIVE', ownerId: other.id });
    expect(dog.status).toBe('PENDING');
    expect(dog.ownerId).toBe(owner.id);
  });

  it('treats available as true unless explicitly false', async () => {
    expect((await createDog(owner.token)).available).toBe(true);
    expect((await createDog(owner.token, { available: false })).available).toBe(false);
  });

  it.each([
    ['name', { name: '' }, 'Dog name is required'],
    ['breed', { breed: '  ' }, 'Breed is required'],
    ['gender', { gender: 'other' }, 'Gender must be MALE or FEMALE'],
    ['dateOfBirth', { dateOfBirth: 'yesterday' }, 'Valid date of birth is required'],
    ['weight', { weight: 0 }, 'Weight must be a positive number'],
    ['color', { color: '' }, 'Color is required'],
    ['description', { description: 'short' }, 'Description must be at least 10 characters'],
    ['city', { city: '' }, 'City is required'],
    ['county', { county: '' }, 'County is required'],
    ['studFee', { studFee: -1 }, 'Stud fee must be a positive number'],
  ])('validates %s', async (_field, overrides, message) => {
    expectValidationError(await post('/api/dogs', dogPayload(overrides), { token: owner.token }), message);
  });

  it('requires authentication', async () => {
    expectError(await post('/api/dogs', dogPayload()), 401, UNAUTHORIZED);
  });
});

describe('GET /api/dogs (browse)', () => {
  // A breed unique to this run isolates the listing from other test files
  const breed = `Contractbreed ${uid()}`;
  let ids: Record<string, string>;

  beforeAll(async () => {
    const make = (o: Record<string, unknown>) => createActiveDog(owner.token, admin.token, { breed, ...o });
    const young = await make({ gender: 'MALE', dateOfBirth: dobForAge(1), city: 'Manchester', county: 'Greater Manchester' });
    const mid = await make({ gender: 'FEMALE', dateOfBirth: dobForAge(4), city: 'Leeds', county: 'West Yorkshire' });
    const old = await make({ gender: 'MALE', dateOfBirth: dobForAge(8), available: false, city: 'Leeds', county: 'West Yorkshire' });
    const pending = await createDog(owner.token, { breed });
    ids = { young: young.id, mid: mid.id, old: old.id, pending: pending.id };
  });

  const browse = (query: Record<string, string | number>) =>
    get('/api/dogs?' + new URLSearchParams({ breed, ...Object.fromEntries(Object.entries(query).map(([k, v]) => [k, String(v)])) }));

  it('lists ACTIVE dogs only, newest first, as summary cards', async () => {
    const res = await browse({});
    expect(res.status).toBe(200);
    expectKeys(res.body, ['success', 'dogs', 'total', 'page', 'totalPages']);
    expect(res.body).toMatchObject({ success: true, total: 3, page: 1, totalPages: 1 });
    expect(res.body.dogs.map((d: any) => d.id)).toEqual([ids.old, ids.mid, ids.young]);

    for (const dog of res.body.dogs) {
      expectKeys(dog, DOG_CARD_KEYS, 'card');
      expectKeys(dog.owner, OWNER_CARD_KEYS, 'card.owner');
      expect(dog.status).toBe('ACTIVE');
    }
  });

  it('filters by breed, case-insensitive substring', async () => {
    const res = await get('/api/dogs?' + new URLSearchParams({ breed: breed.toUpperCase().slice(3) }));
    expect(res.body.total).toBe(3);
  });

  it('filters by gender (case-insensitive) and ignores invalid values', async () => {
    expect((await browse({ gender: 'female' })).body.dogs.map((d: any) => d.id)).toEqual([ids.mid]);
    expect((await browse({ gender: 'MALE' })).body.total).toBe(2);
    expect((await browse({ gender: 'robot' })).body.total).toBe(3);
  });

  it('filters by city and county, case-insensitive substring', async () => {
    expect((await browse({ city: 'leed' })).body.total).toBe(2);
    expect((await browse({ county: 'greater manchester' })).body.dogs.map((d: any) => d.id)).toEqual([ids.young]);
  });

  it('filters by age range (inclusive, in whole years)', async () => {
    expect((await browse({ minAge: 4 })).body.dogs.map((d: any) => d.id)).toEqual([ids.old, ids.mid]);
    expect((await browse({ maxAge: 4 })).body.dogs.map((d: any) => d.id)).toEqual([ids.mid, ids.young]);
    expect((await browse({ minAge: 2, maxAge: 5 })).body.dogs.map((d: any) => d.id)).toEqual([ids.mid]);
  });

  it('filters to available dogs only when available=true', async () => {
    expect((await browse({ available: 'true' })).body.total).toBe(2);
    expect((await browse({ available: 'false' })).body.total).toBe(3);
  });

  it('paginates', async () => {
    const p1 = await browse({ limit: 2, page: 1 });
    expect(p1.body).toMatchObject({ total: 3, page: 1, totalPages: 2 });
    expect(p1.body.dogs.map((d: any) => d.id)).toEqual([ids.old, ids.mid]);

    const p2 = await browse({ limit: 2, page: 2 });
    expect(p2.body).toMatchObject({ total: 3, page: 2, totalPages: 2 });
    expect(p2.body.dogs.map((d: any) => d.id)).toEqual([ids.young]);

    const beyond = await browse({ limit: 2, page: 9 });
    expect(beyond.body).toMatchObject({ dogs: [], total: 3, page: 9, totalPages: 2 });
  });

  it('falls back to sane defaults for bad pagination params', async () => {
    const res = await browse({ page: 'abc', limit: 'xyz' });
    expect(res.status).toBe(200);
    expect(res.body.page).toBe(1);
    expect((await browse({ page: -5 })).body.page).toBe(1);
    // limit: 0 or non-numeric → default (12); negative → clamped to 1
    expect((await browse({ limit: 0 })).body.totalPages).toBe(1);
    expect((await browse({ limit: -3 })).body.totalPages).toBe(3);
    expect((await browse({ limit: 1 })).body.totalPages).toBe(3);
  });

  it('returns empty results, not an error, when nothing matches', async () => {
    const res = await get('/api/dogs?breed=' + encodeURIComponent(`nothing-${uid()}`));
    expect(res.status).toBe(200);
    expect(res.body).toEqual({ success: true, dogs: [], total: 0, page: 1, totalPages: 0 });
  });

  it('is public', async () => {
    expect((await browse({})).status).toBe(200);
  });
});

describe('GET /api/dogs/my-dogs', () => {
  it("lists the caller's dogs in every status, newest first", async () => {
    const me = await registerUser();
    const a = await createDog(me.token);
    const b = await createActiveDog(me.token, admin.token);
    await createDog(other.token);

    const res = await get('/api/dogs/my-dogs', { token: me.token });
    expect(res.status).toBe(200);
    expectKeys(res.body, ['success', 'dogs', 'total']);
    expect(res.body.total).toBe(2);
    expect(res.body.dogs.map((d: any) => d.id)).toEqual([b.id, a.id]);
    expect(res.body.dogs.map((d: any) => d.status)).toEqual(['ACTIVE', 'PENDING']);
    for (const dog of res.body.dogs) {
      expectKeys(dog, [...DOG_KEYS, 'owner'], 'dog');
      expectKeys(dog.owner, OWNER_STD_KEYS, 'dog.owner');
    }
  });

  it('requires authentication', async () => {
    expectError(await get('/api/dogs/my-dogs'), 401, UNAUTHORIZED);
  });
});

describe('GET /api/dogs/:id', () => {
  it('returns the full listing with owner contact details and reviews', async () => {
    const dog = await createActiveDog(owner.token, admin.token);
    const res = await get(`/api/dogs/${dog.id}`);
    expect(res.status).toBe(200);
    expectKeys(res.body, ['success', 'dog']);
    expectKeys(res.body.dog, [...DOG_KEYS, 'owner', 'reviews'], 'dog');
    expectKeys(res.body.dog.owner, OWNER_DETAIL_KEYS, 'dog.owner');
    expect(res.body.dog.owner).toMatchObject({ id: owner.id, email: owner.email, phone: null, verified: false });
    expect(res.body.dog.reviews).toEqual([]);
  });

  it('hides non-ACTIVE listings from everyone but the owner and admins', async () => {
    const dog = await createDog(owner.token);

    expectBareError(await get(`/api/dogs/${dog.id}`), 404, 'Dog not found');
    expectBareError(await get(`/api/dogs/${dog.id}`, { token: other.token }), 404, 'Dog not found');

    const asOwner = await get(`/api/dogs/${dog.id}`, { token: owner.token });
    expect(asOwner.status).toBe(200);
    expect(asOwner.body.dog.status).toBe('PENDING');

    expect((await get(`/api/dogs/${dog.id}`, { token: admin.token })).status).toBe(200);
  });

  it('counts views from visitors, but not from the owner or admins', async () => {
    const dog = await createActiveDog(owner.token, admin.token);
    const views = async () => (await sql(`SELECT views FROM dogs WHERE id = $1`, [dog.id]))[0].views;

    await get(`/api/dogs/${dog.id}`, { token: owner.token });
    await get(`/api/dogs/${dog.id}`, { token: admin.token });
    await get(`/api/dogs/${dog.id}`);
    await get(`/api/dogs/${dog.id}`, { token: other.token });

    await eventually(async () => expect(await views()).toBe(2));
  });

  it('treats an invalid token as anonymous rather than rejecting', async () => {
    const dog = await createActiveDog(owner.token, admin.token);
    expect((await get(`/api/dogs/${dog.id}`, { token: 'garbage' })).status).toBe(200);
  });

  it('404s for an unknown id', async () => {
    expectBareError(await get('/api/dogs/cdoesnotexist0000000000000'), 404, 'Dog not found');
  });
});

describe('PUT /api/dogs/:id', () => {
  it('applies a partial update and returns the dog with owner', async () => {
    const dog = await createDog(owner.token, { temperament: ['Calm'] });
    const res = await put(
      `/api/dogs/${dog.id}`,
      { name: 'Renamed', weight: 31.5, vaccinated: true, studFee: 400, vetName: 'Dr Who' },
      { token: owner.token },
    );
    expect(res.status, res.text).toBe(200);
    expectKeys(res.body, ['success', 'dog']);
    expectKeys(res.body.dog, [...DOG_KEYS, 'owner'], 'dog');
    expectKeys(res.body.dog.owner, OWNER_STD_KEYS, 'dog.owner');
    expect(res.body.dog).toMatchObject({
      name: 'Renamed', weight: 31.5, vaccinated: true, studFee: 400, vetName: 'Dr Who',
      breed: dog.breed, temperament: ['Calm'], color: dog.color,
    });
  });

  it('clears nullable fields given empty values', async () => {
    const dog = await createDog(owner.token, { vetName: 'Dr A', studFee: 100, postcode: 'SW1A 1AA' });
    const res = await put(
      `/api/dogs/${dog.id}`,
      { vetName: '', studFee: null, postcode: '', latitude: LONDON.latitude, longitude: LONDON.longitude },
      { token: owner.token },
    );
    expect(res.body.dog).toMatchObject({ vetName: null, studFee: null, postcode: null });
  });

  it('falls back to the first remaining image when the main image is removed', async () => {
    const dog = await createDog(owner.token, {
      images: ['https://img/a.jpg', 'https://img/b.jpg'], mainImage: 'https://img/a.jpg',
    });
    const res = await put(`/api/dogs/${dog.id}`, { images: ['https://img/b.jpg'] }, { token: owner.token });
    expect(res.body.dog).toMatchObject({ images: ['https://img/b.jpg'], mainImage: 'https://img/b.jpg' });

    const emptied = await put(`/api/dogs/${dog.id}`, { images: [] }, { token: owner.token });
    expect(emptied.body.dog).toMatchObject({ images: [], mainImage: null });
  });

  it('does not let owners change the moderation status', async () => {
    const dog = await createDog(owner.token);
    const res = await put(`/api/dogs/${dog.id}`, { status: 'ACTIVE' }, { token: owner.token });
    expect(res.status).toBe(200);
    expect(res.body.dog.status).toBe('PENDING');
  });

  it('lets admins change the status', async () => {
    const dog = await createDog(owner.token);
    const res = await put(`/api/dogs/${dog.id}`, { status: 'ACTIVE' }, { token: admin.token });
    expect(res.body.dog.status).toBe('ACTIVE');
  });

  it('resubmits a rejected listing for review when the owner edits it', async () => {
    const dog = await createDog(owner.token);
    await put(`/api/admin/dogs/${dog.id}/reject`, { reason: 'Blurry photos' }, { token: admin.token });

    const res = await put(`/api/dogs/${dog.id}`, { description: 'Now with much better photos.' }, { token: owner.token });
    expect(res.body.dog).toMatchObject({ status: 'PENDING', rejectionReason: null });
  });

  it('keeps an approved listing ACTIVE when the owner edits it', async () => {
    const dog = await createActiveDog(owner.token, admin.token);
    const res = await put(`/api/dogs/${dog.id}`, { name: 'Still live' }, { token: owner.token });
    expect(res.body.dog.status).toBe('ACTIVE');
  });

  it('lets admins edit any dog; forbids other users', async () => {
    const dog = await createDog(owner.token);
    expectBareError(await put(`/api/dogs/${dog.id}`, { name: 'Mine now' }, { token: other.token }), 403, 'Not authorized');
    expect((await put(`/api/dogs/${dog.id}`, { name: 'By admin' }, { token: admin.token })).body.dog.name).toBe('By admin');
  });

  it.each([
    [{ name: '' }, 'Dog name cannot be empty'],
    [{ gender: 'x' }, 'Gender must be MALE or FEMALE'],
    [{ weight: -2 }, 'Weight must be a positive number'],
    [{ description: 'tiny' }, 'Description must be at least 10 characters'],
    [{ previousLitters: -1 }, 'Previous litters must be a non-negative number'],
  ])('validates %j', async (body, message) => {
    const dog = await createDog(owner.token);
    expectValidationError(await put(`/api/dogs/${dog.id}`, body, { token: owner.token }), message);
  });

  it('404s for an unknown id and requires authentication', async () => {
    expectBareError(await put('/api/dogs/cdoesnotexist0000000000000', { name: 'X' }, { token: owner.token }), 404, 'Dog not found');
    expectError(await put('/api/dogs/anything', { name: 'X' }), 401, UNAUTHORIZED);
  });
});

describe('DELETE /api/dogs/:id', () => {
  it('lets the owner delete', async () => {
    const dog = await createDog(owner.token);
    const res = await del(`/api/dogs/${dog.id}`, { token: owner.token });
    expect(res.status).toBe(200);
    expect(res.body).toEqual({ success: true, message: 'Dog deleted successfully' });
    expectBareError(await get(`/api/dogs/${dog.id}`, { token: owner.token }), 404, 'Dog not found');
  });

  it('lets admins delete any dog', async () => {
    const dog = await createDog(owner.token);
    expect((await del(`/api/dogs/${dog.id}`, { token: admin.token })).status).toBe(200);
  });

  it('forbids other users', async () => {
    const dog = await createDog(owner.token);
    expectBareError(await del(`/api/dogs/${dog.id}`, { token: other.token }), 403, 'Not authorized');
  });

  it('cascades to reviews and favourites', async () => {
    const dog = await createActiveDog(owner.token, admin.token);
    await post('/api/reviews', { dogId: dog.id, rating: 5, comment: 'Lovely dog!' }, { token: other.token });
    await post(`/api/favorites/${dog.id}`, undefined, { token: other.token });

    expect((await del(`/api/dogs/${dog.id}`, { token: owner.token })).status).toBe(200);
    expect((await get('/api/favorites/ids', { token: other.token })).body.ids).not.toContain(dog.id);
    expect((await get(`/api/reviews/dog/${dog.id}`)).body.reviews).toEqual([]);
  });

  it('404s for an unknown id and requires authentication', async () => {
    expectBareError(await del('/api/dogs/cdoesnotexist0000000000000', { token: owner.token }), 404, 'Dog not found');
    expectError(await del('/api/dogs/anything'), 401, UNAUTHORIZED);
  });
});

describe('POST /api/dogs/:id/images', () => {
  // Successful uploads need Cloudinary and are out of scope; the guards
  // before the upload are part of the contract
  it('rejects a request without files', async () => {
    const dog = await createDog(owner.token);
    expectBareError(await post(`/api/dogs/${dog.id}/images`, {}, { token: owner.token }), 400, 'No files uploaded');
  });

  it('requires authentication', async () => {
    expectError(await post('/api/dogs/anything/images', {}), 401, UNAUTHORIZED);
  });
});

describe('approval round-trip', () => {
  it('a listing appears in browse only after approval', async () => {
    const breed = `Roundtrip ${uid()}`;
    const dog = await createDog(owner.token, { breed });
    const query = '/api/dogs?breed=' + encodeURIComponent(breed);

    expect((await get(query)).body.total).toBe(0);
    await approveDog(admin.token, dog.id);
    expect((await get(query)).body.dogs.map((d: any) => d.id)).toEqual([dog.id]);
  });
});
