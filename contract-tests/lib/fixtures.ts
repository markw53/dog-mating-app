import { expect } from 'vitest';
import { post, put } from './api.ts';
import { promoteToAdmin } from './db.ts';

let seq = 0;
/** Short id that is unique across the run — keeps fixtures isolated */
export function uid(): string {
  seq++;
  return `${Date.now().toString(36)}${seq.toString(36)}${Math.random().toString(36).slice(2, 6)}`;
}

export interface TestUser {
  id: string;
  email: string;
  password: string;
  token: string;
  user: any;
}

export async function registerUser(overrides: Record<string, unknown> = {}): Promise<TestUser> {
  const password = (overrides.password as string) ?? 'correct-horse-battery';
  const email = (overrides.email as string) ?? `user-${uid()}@example.com`;
  const res = await post('/api/auth/register', {
    email,
    password,
    firstName: 'Test',
    lastName: 'User',
    ...overrides,
  });
  expect(res.status, `register failed: ${res.text}`).toBe(201);
  return { id: res.body.user.id, email: res.body.user.email, password, token: res.body.token, user: res.body.user };
}

export async function registerAdmin(): Promise<TestUser> {
  const admin = await registerUser({ firstName: 'Admin' });
  await promoteToAdmin(admin.id);
  return admin;
}

// Central London. Always sending coordinates keeps the server from calling
// out to the geocoding APIs (postcodes.io / Nominatim).
export const LONDON = { latitude: 51.5074, longitude: -0.1278 };

/** Date of birth for a dog that is `years` old (with a month of margin either side) */
export function dobForAge(years: number): string {
  const d = new Date();
  d.setUTCFullYear(d.getUTCFullYear() - years);
  d.setUTCMonth(d.getUTCMonth() - 1);
  return d.toISOString().slice(0, 10);
}

export function dogPayload(overrides: Record<string, unknown> = {}) {
  return {
    name: `Rex ${uid()}`,
    breed: 'Labrador Retriever',
    gender: 'MALE',
    dateOfBirth: dobForAge(3),
    weight: 30,
    color: 'Yellow',
    description: 'A friendly and healthy dog with a great temperament.',
    city: 'London',
    county: 'Greater London',
    ...LONDON,
    ...overrides,
  };
}

export async function createDog(token: string, overrides: Record<string, unknown> = {}) {
  const res = await post('/api/dogs', dogPayload(overrides), { token });
  expect(res.status, `create dog failed: ${res.text}`).toBe(201);
  return res.body.dog;
}

export async function approveDog(adminToken: string, dogId: string) {
  const res = await put(`/api/admin/dogs/${dogId}/approve`, undefined, { token: adminToken });
  expect(res.status, `approve failed: ${res.text}`).toBe(200);
  return res.body.dog;
}

export async function createActiveDog(ownerToken: string, adminToken: string, overrides: Record<string, unknown> = {}) {
  const dog = await createDog(ownerToken, overrides);
  return approveDog(adminToken, dog.id);
}
