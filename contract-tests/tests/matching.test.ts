import { beforeAll, describe, expect, it } from 'vitest';
import { get, put } from '../lib/api.ts';
import { createActiveDog, createDog, dobForAge, registerAdmin, registerUser, uid, type TestUser } from '../lib/fixtures.ts';
import {
  expectBareError, expectError, expectKeys, MATCH_DOG_KEYS, MATCH_KEYS_NO_DISTANCE,
  MATCH_KEYS_WITH_DISTANCE, OWNER_CARD_KEYS, UNAUTHORIZED,
} from '../lib/shapes.ts';

// Haversine, km — the published scoring formula
function distanceKm(lat1: number, lon1: number, lat2: number, lon2: number) {
  const rad = (d: number) => (d * Math.PI) / 180;
  const dLat = rad(lat2 - lat1);
  const dLon = rad(lon2 - lon1);
  const a = Math.sin(dLat / 2) ** 2 + Math.cos(rad(lat1)) * Math.cos(rad(lat2)) * Math.sin(dLon / 2) ** 2;
  return 6371 * 2 * Math.atan2(Math.sqrt(a), Math.sqrt(1 - a));
}

// Shetland: far from every other fixture (they default to London), so the
// "nearby" count can't be polluted by dogs from other test files
const SOURCE_AT = { latitude: 60.15, longitude: -1.15 };
const NEAR_AT = { latitude: 60.24, longitude: -1.15 }; // ~10 km
const FAR_AT = { latitude: 57.5, longitude: -1.15 }; // ~295 km

const breed = `Matchbreed ${uid()}`;
let owner: TestUser;
let breeder: TestUser;
let admin: TestUser;
let source: any;
let statsBefore: any;
let ideal: any;
let mixed: any;
let noCoords: any;
const excluded: string[] = [];

beforeAll(async () => {
  [owner, breeder, admin] = await Promise.all([registerUser(), registerUser({ firstName: 'Breeder' }), registerAdmin()]);

  source = await createDog(owner.token, {
    breed, gender: 'MALE', dateOfBirth: dobForAge(3), vaccinated: true, neutered: false,
    temperament: ['Friendly', 'Calm'], ...SOURCE_AT,
  });
  statsBefore = (await get(`/api/matching/${source.id}/stats`, { token: owner.token })).body.stats;

  const female = { gender: 'FEMALE', neutered: false, available: true };

  ideal = await createActiveDog(breeder.token, admin.token, {
    ...female, breed, dateOfBirth: dobForAge(3), vaccinated: true, temperament: ['Friendly'],
    studFee: 300, studFeeNegotiable: true, previousLitters: 1, postcode: 'ZE1 0AA', ...NEAR_AT,
  });
  mixed = await createActiveDog(breeder.token, admin.token, {
    ...female, breed: `Other ${uid()}`, dateOfBirth: dobForAge(6), vaccinated: false, temperament: ['Shy'], ...FAR_AT,
  });
  noCoords = await createActiveDog(breeder.token, admin.token, {
    ...female, breed, dateOfBirth: dobForAge(3), vaccinated: true, ...SOURCE_AT,
  });
  // Clearing coordinates explicitly skips geocoding
  await put(`/api/dogs/${noCoords.id}`, { latitude: '', longitude: '' }, { token: breeder.token });

  // Never candidates: same owner, neutered, unavailable, not yet approved, same gender
  const near = { breed, ...NEAR_AT };
  excluded.push(
    (await createActiveDog(owner.token, admin.token, { ...female, ...near })).id,
    (await createActiveDog(breeder.token, admin.token, { ...female, ...near, neutered: true })).id,
    (await createActiveDog(breeder.token, admin.token, { ...female, ...near, available: false })).id,
    (await createDog(breeder.token, { ...female, ...near })).id,
    (await createActiveDog(breeder.token, admin.token, { ...near, gender: 'MALE' })).id,
  );
});

const matches = (query = '', token = owner.token) => get(`/api/matching/${source.id}/matches${query}`, { token });

describe('GET /api/matching/:dogId/matches', () => {
  it('returns the source dog summary and scored matches, best first', async () => {
    const res = await matches('?minScore=0&limit=50');
    expect(res.status).toBe(200);
    expectKeys(res.body, ['success', 'sourceDog', 'matches', 'total']);
    expect(res.body.sourceDog).toEqual({ id: source.id, name: source.name, breed, gender: 'male', age: 3 });
    expect(res.body.total).toBe(res.body.matches.length);

    const scores = res.body.matches.map((m: any) => m.matchScore);
    expect(scores).toEqual([...scores].sort((a, b) => b - a));
  });

  it('excludes same-owner, neutered, unavailable, unapproved and same-gender dogs', async () => {
    const ids = (await matches('?minScore=0&limit=50')).body.matches.map((m: any) => m.dog.id);
    expect(ids).toEqual(expect.arrayContaining([ideal.id, mixed.id, noCoords.id]));
    for (const id of excluded) expect(ids).not.toContain(id);
    expect(ids).not.toContain(source.id);
  });

  it('scores an ideal match 100 with every reason, and shapes the dog card', async () => {
    const res = await matches('?minScore=0&limit=50');
    const m = res.body.matches.find((x: any) => x.dog.id === ideal.id);
    const km = distanceKm(SOURCE_AT.latitude, SOURCE_AT.longitude, NEAR_AT.latitude, NEAR_AT.longitude);

    expectKeys(m, MATCH_KEYS_WITH_DISTANCE, 'match');
    expect(m.matchScore).toBe(100);
    expect(m.distance).toBeCloseTo(km, 6);
    expect(m.matchReasons).toEqual([
      'Same breed',
      'Similar age',
      'Both vaccinated',
      'Both not neutered',
      `Very close (${Math.round(km)}km away)`,
      'Compatible temperament (1 common traits)',
    ]);

    expectKeys(m.dog, MATCH_DOG_KEYS, 'match.dog');
    expect(m.dog).toMatchObject({
      id: ideal.id,
      _id: ideal.id,
      name: ideal.name,
      breed,
      gender: 'female',
      status: 'active',
      age: 3,
      vaccinated: true,
      neutered: false,
      temperament: ['Friendly'],
      ownerId: breeder.id,
      images: [],
      mainImage: null,
      dateOfBirth: ideal.dateOfBirth,
      createdAt: ideal.createdAt,
    });
    expect(m.dog.location).toEqual({
      city: 'London',
      state: 'Greater London',
      zipCode: 'ZE1 0AA',
      country: 'UK',
      coordinates: { lat: NEAR_AT.latitude, lng: NEAR_AT.longitude },
    });
    expect(m.dog.breeding).toEqual({ available: true, studFee: 300, studFeeNegotiable: true, previousLitters: 1 });
    expectKeys(m.dog.owner, OWNER_CARD_KEYS, 'match.dog.owner');
    expect(m.dog.owner.id).toBe(breeder.id);
  });

  it('scores a weak cross-breed match from the partial criteria', async () => {
    const m = (await matches('?minScore=0&limit=50')).body.matches.find((x: any) => x.dog.id === mixed.id);
    const km = distanceKm(SOURCE_AT.latitude, SOURCE_AT.longitude, FAR_AT.latitude, FAR_AT.longitude);
    // 10 (cross-breed) + 10 (age gap 3) + 10 (not neutered) = 30 of 130
    expect(m.matchScore).toBe(23);
    expect(m.matchReasons).toEqual([
      'Different breed (mixed breeding)',
      'Close in age',
      'Both not neutered',
      `Far away (${Math.round(km)}km away)`,
    ]);
  });

  it('omits distance and coordinates when a dog has no location', async () => {
    const m = (await matches('?minScore=0&limit=50')).body.matches.find((x: any) => x.dog.id === noCoords.id);
    // 50 + 20 + 10 + 10 = 90 of 130
    expect(m.matchScore).toBe(69);
    expectKeys(m, MATCH_KEYS_NO_DISTANCE, 'match without distance');
    expectKeys(m.dog.location, ['city', 'state', 'zipCode', 'country'], 'location without coordinates');
    expect(m.matchReasons).toEqual(['Same breed', 'Similar age', 'Both vaccinated', 'Both not neutered']);
  });

  it('applies minScore (default 30) and limit (default 10, max 50)', async () => {
    const byDefault = (await matches()).body.matches;
    expect(byDefault.length).toBeLessThanOrEqual(10);
    for (const m of byDefault) expect(m.matchScore).toBeGreaterThanOrEqual(30);
    expect(byDefault.map((m: any) => m.dog.id)).not.toContain(mixed.id);

    const strict = (await matches('?minScore=70&limit=50')).body.matches;
    expect(strict.map((m: any) => m.dog.id)).toContain(ideal.id);
    expect(strict.map((m: any) => m.dog.id)).not.toContain(noCoords.id);

    expect((await matches('?minScore=0&limit=1')).body.matches).toHaveLength(1);
    expect((await matches('?minScore=0&limit=-5')).body.matches).toHaveLength(1);
    expect((await matches('?minScore=abc')).status).toBe(200);
  });

  it('is limited to the owner and admins', async () => {
    expect((await matches('', admin.token)).status).toBe(200);
    expectBareError(await matches('', breeder.token), 403, 'Not authorized to view matches for this dog');
    expectBareError(await get('/api/matching/cdoesnotexist0000000000000/matches', { token: owner.token }), 404, 'Dog not found');
    expectError(await get(`/api/matching/${source.id}/matches`), 401, UNAUTHORIZED);
  });
});

describe('GET /api/matching/:dogId/stats', () => {
  it('counts potential, same-breed and nearby (≤50 km) candidates', async () => {
    const res = await get(`/api/matching/${source.id}/stats`, { token: owner.token });
    expect(res.status).toBe(200);
    expectKeys(res.body, ['success', 'stats']);
    expectKeys(res.body.stats, ['totalPotential', 'sameBreed', 'nearby', 'breedCompatibility']);

    const s = res.body.stats;
    expect(statsBefore.sameBreed).toBe(0);
    expect(statsBefore.nearby).toBe(0);
    expect(s.totalPotential).toBe(statsBefore.totalPotential + 3);
    expect(s.sameBreed).toBe(2);
    expect(s.nearby).toBe(1);
    expect(s.breedCompatibility).toBe(Math.round((s.sameBreed / s.totalPotential) * 100));
  });

  it('reports zero nearby when the source dog has no coordinates', async () => {
    const dog = await createDog(owner.token, { breed });
    await put(`/api/dogs/${dog.id}`, { latitude: '', longitude: '' }, { token: owner.token });
    const s = (await get(`/api/matching/${dog.id}/stats`, { token: owner.token })).body.stats;
    expect(s.nearby).toBe(0);
    expect(s.sameBreed).toBe(2);
  });

  it('is limited to the owner and admins', async () => {
    expect((await get(`/api/matching/${source.id}/stats`, { token: admin.token })).status).toBe(200);
    expectBareError(await get(`/api/matching/${source.id}/stats`, { token: breeder.token }), 403, 'Not authorized');
    expectBareError(await get('/api/matching/cdoesnotexist0000000000000/stats', { token: owner.token }), 404, 'Dog not found');
    expectError(await get(`/api/matching/${source.id}/stats`), 401, UNAUTHORIZED);
  });
});
