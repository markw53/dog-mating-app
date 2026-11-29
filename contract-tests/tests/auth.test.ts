import { createHash, randomBytes } from 'node:crypto';
import { beforeAll, describe, expect, it } from 'vitest';
import { get, post, put } from '../lib/api.ts';
import { eventually, sql } from '../lib/db.ts';
import { registerUser, uid, type TestUser } from '../lib/fixtures.ts';
import { decodeToken, signToken, verifySignature } from '../lib/jwt.ts';
import {
  expectError, expectIsoDate, expectKeys, expectValidationError, ID, UNAUTHORIZED, USER_KEYS,
} from '../lib/shapes.ts';

describe('POST /api/auth/register', () => {
  it('creates a user and returns a token', async () => {
    const email = `new-${uid()}@example.com`;
    const res = await post('/api/auth/register', {
      email,
      password: 'password123',
      firstName: 'Jane',
      lastName: 'Doe',
    });

    expect(res.status).toBe(201);
    expectKeys(res.body, ['success', 'token', 'user']);
    expect(res.body.success).toBe(true);
    expectKeys(res.body.user, USER_KEYS, 'user');
    expect(res.body.user).toMatchObject({
      email,
      firstName: 'Jane',
      lastName: 'Doe',
      role: 'USER',
      phone: null,
      avatar: null,
      verified: false,
      address: null,
      city: null,
      county: null,
      postcode: null,
      country: 'UK',
    });
    expect(res.body.user.id).toMatch(ID);
    expectIsoDate(res.body.user.createdAt);
    expectIsoDate(res.body.user.updatedAt);
  });

  it('issues an HS256 JWT carrying the user id, valid for 7 days', async () => {
    const { token, id } = await registerUser();
    const { header, payload } = decodeToken(token);
    expect(header.alg).toBe('HS256');
    expect(payload.id).toBe(id);
    expect(payload.exp - payload.iat).toBe(7 * 24 * 60 * 60);
    expect(verifySignature(token)).toBe(true);
  });

  it('lowercases the email', async () => {
    const local = `MiXeD-${uid()}`;
    const res = await post('/api/auth/register', {
      email: `${local}@Example.COM`,
      password: 'password123',
      firstName: 'A',
      lastName: 'B',
    });
    expect(res.status).toBe(201);
    expect(res.body.user.email).toBe(`${local.toLowerCase()}@example.com`);
  });

  // express-validator's normalizeEmail() canonicalises Gmail addresses:
  // dots and "+tag" suffixes are stripped. Login applies the same rule, so a
  // replacement must too, or these users can no longer sign in.
  it('canonicalises Gmail addresses (dots and +tags removed)', async () => {
    const tag = uid();
    const res = await post('/api/auth/register', {
      email: `first.last.${tag}+dogs@gmail.com`,
      password: 'password123',
      firstName: 'A',
      lastName: 'B',
    });
    expect(res.status).toBe(201);
    expect(res.body.user.email).toBe(`firstlast${tag}@gmail.com`);

    const login = await post('/api/auth/login', {
      email: `First.Last.${tag}+other@GMAIL.com`,
      password: 'password123',
    });
    expect(login.status).toBe(200);
    expect(login.body.user.id).toBe(res.body.user.id);
  });

  it('strips spaces, dashes and brackets from the phone number', async () => {
    const { user } = await registerUser({ phone: '(07700) 900-123' });
    expect(user.phone).toBe('07700900123');
  });

  it('treats a blank phone as not provided', async () => {
    const { user } = await registerUser({ phone: '' });
    expect(user.phone).toBeNull();
  });

  it('rejects an invalid phone number', async () => {
    const res = await post('/api/auth/register', {
      email: `p-${uid()}@example.com`, password: 'password123', firstName: 'A', lastName: 'B', phone: 'not-a-phone',
    });
    expectValidationError(res, 'Invalid phone number');
  });

  it('rejects a duplicate email', async () => {
    const existing = await registerUser();
    const res = await post('/api/auth/register', {
      email: existing.email, password: 'password123', firstName: 'A', lastName: 'B',
    });
    expectError(res, 400, 'Email already registered');
  });

  it('rejects a duplicate email that differs only in case', async () => {
    const existing = await registerUser();
    const res = await post('/api/auth/register', {
      email: existing.email.toUpperCase(), password: 'password123', firstName: 'A', lastName: 'B',
    });
    expectError(res, 400, 'Email already registered');
  });

  it.each([
    [{ email: 'not-an-email', password: 'password123', firstName: 'A', lastName: 'B' }, 'Valid email is required'],
    [{ password: 'password123', firstName: 'A', lastName: 'B' }, 'Valid email is required'],
    [{ email: 'ok@example.com', password: 'short', firstName: 'A', lastName: 'B' }, 'Password must be at least 8 characters'],
    [{ email: 'ok@example.com', password: 'password123', firstName: '   ', lastName: 'B' }, 'First name is required'],
    [{ email: 'ok@example.com', password: 'password123', firstName: 'A' }, 'Last name is required'],
  ])('validates input: %j → "%s"', async (body, message) => {
    expectValidationError(await post('/api/auth/register', body), message);
  });

  it('never returns the password hash', async () => {
    const res = await post('/api/auth/register', {
      email: `h-${uid()}@example.com`, password: 'password123', firstName: 'A', lastName: 'B',
    });
    expect(res.text).not.toContain('password');
    expect(res.text).not.toMatch(/\$2[aby]\$/);
  });
});

describe('POST /api/auth/login', () => {
  let user: TestUser;
  beforeAll(async () => {
    user = await registerUser();
  });

  it('returns a token and the user', async () => {
    const res = await post('/api/auth/login', { email: user.email, password: user.password });
    expect(res.status).toBe(200);
    expectKeys(res.body, ['success', 'token', 'user']);
    expect(res.body.success).toBe(true);
    expectKeys(res.body.user, USER_KEYS, 'user');
    expect(res.body.user.id).toBe(user.id);
    expect(decodeToken(res.body.token).payload.id).toBe(user.id);
  });

  it('matches the email case-insensitively', async () => {
    const res = await post('/api/auth/login', { email: user.email.toUpperCase(), password: user.password });
    expect(res.status).toBe(200);
  });

  it('rejects a wrong password', async () => {
    expectError(await post('/api/auth/login', { email: user.email, password: 'wrong-password' }), 401, 'Invalid credentials');
  });

  it('gives an unknown email the same response as a wrong password', async () => {
    expectError(
      await post('/api/auth/login', { email: `nobody-${uid()}@example.com`, password: 'whatever1' }),
      401,
      'Invalid credentials',
    );
  });

  it('validates input', async () => {
    expectValidationError(await post('/api/auth/login', { email: 'bad', password: 'x' }), 'Valid email is required');
    expectValidationError(await post('/api/auth/login', { email: user.email }), 'Password is required');
  });
});

describe('authentication on protected routes', () => {
  let user: TestUser;
  beforeAll(async () => {
    user = await registerUser();
  });

  it('GET /api/auth/me returns the current user', async () => {
    const res = await get('/api/auth/me', { token: user.token });
    expect(res.status).toBe(200);
    expectKeys(res.body, ['success', 'user']);
    expectKeys(res.body.user, USER_KEYS, 'user');
    expect(res.body.user).toEqual(user.user);
  });

  it('rejects a missing token', async () => {
    expectError(await get('/api/auth/me'), 401, UNAUTHORIZED);
  });

  it('rejects a malformed Authorization header', async () => {
    expectError(await get('/api/auth/me', { headers: { authorization: 'Bearer' } }), 401, UNAUTHORIZED);
    expectError(await get('/api/auth/me', { headers: { authorization: 'Basic abc' } }), 401, UNAUTHORIZED);
    expectError(await get('/api/auth/me', { token: 'garbage' }), 401, UNAUTHORIZED);
  });

  it('accepts any valid HS256 token signed with JWT_SECRET (existing sessions survive a redeploy)', async () => {
    const now = Math.floor(Date.now() / 1000);
    const token = signToken({ id: user.id, iat: now, exp: now + 3600 });
    const res = await get('/api/auth/me', { token });
    expect(res.status).toBe(200);
    expect(res.body.user.id).toBe(user.id);
  });

  it('rejects a token signed with another secret', async () => {
    const now = Math.floor(Date.now() / 1000);
    const token = signToken({ id: user.id, iat: now, exp: now + 3600 }, 'some-other-secret');
    expectError(await get('/api/auth/me', { token }), 401, UNAUTHORIZED);
  });

  it('rejects an expired token', async () => {
    const now = Math.floor(Date.now() / 1000);
    const token = signToken({ id: user.id, iat: now - 7200, exp: now - 3600 });
    expectError(await get('/api/auth/me', { token }), 401, UNAUTHORIZED);
  });

  it('rejects a valid token for a user that no longer exists', async () => {
    const now = Math.floor(Date.now() / 1000);
    const token = signToken({ id: 'cdoesnotexist0000000000000', iat: now, exp: now + 3600 });
    expectError(await get('/api/auth/me', { token }), 401, UNAUTHORIZED);
  });
});

describe('PUT /api/auth/profile', () => {
  it('updates the provided fields and returns the user', async () => {
    const user = await registerUser({ phone: '07700900123' });
    const res = await put(
      '/api/auth/profile',
      { firstName: 'Updated', city: 'Leeds', county: 'West Yorkshire', postcode: 'LS1 1AA', address: '1 High St' },
      { token: user.token },
    );
    expect(res.status).toBe(200);
    expectKeys(res.body, ['success', 'user']);
    expectKeys(res.body.user, USER_KEYS, 'user');
    expect(res.body.user).toMatchObject({
      firstName: 'Updated',
      lastName: 'User',
      phone: '07700900123',
      city: 'Leeds',
      county: 'West Yorkshire',
      postcode: 'LS1 1AA',
      address: '1 High St',
      country: 'UK',
    });
  });

  it('clears nullable fields given an empty string, ignores blank names', async () => {
    const user = await registerUser({ phone: '07700900123' });
    await put('/api/auth/profile', { city: 'York' }, { token: user.token });
    const res = await put('/api/auth/profile', { phone: '', city: '', firstName: '' }, { token: user.token });
    expect(res.status).toBe(200);
    expect(res.body.user.phone).toBeNull();
    expect(res.body.user.city).toBeNull();
    expect(res.body.user.firstName).toBe('Test');
  });

  it('cannot change email, role or verified status', async () => {
    const user = await registerUser();
    const res = await put(
      '/api/auth/profile',
      { email: 'hijack@example.com', role: 'ADMIN', verified: true, password: 'x' },
      { token: user.token },
    );
    expect(res.status).toBe(200);
    expect(res.body.user).toMatchObject({ email: user.email, role: 'USER', verified: false });
  });

  it('requires authentication', async () => {
    expectError(await put('/api/auth/profile', { firstName: 'X' }), 401, UNAUTHORIZED);
  });
});

describe('POST /api/auth/upload-avatar', () => {
  it('rejects a request without a file', async () => {
    const user = await registerUser();
    expectError(await post('/api/auth/upload-avatar', {}, { token: user.token }), 400, 'No file uploaded');
  });

  it('requires authentication', async () => {
    expectError(await post('/api/auth/upload-avatar', {}), 401, UNAUTHORIZED);
  });
});

describe('password reset', () => {
  const GENERIC = { success: true, message: 'If that email is registered, a reset link has been sent' };
  const INVALID_LINK = 'This reset link is invalid or has expired. Please request a new one.';
  const sha256 = (s: string) => createHash('sha256').update(s).digest('hex');

  // The raw token only ever leaves the server by email, so tests plant a
  // token row whose raw value they know. Only its SHA-256 hash is stored.
  async function plantResetToken(userId: string, { expiresInMs = 3_600_000, used = false } = {}) {
    const raw = randomBytes(32).toString('hex');
    await sql(
      `INSERT INTO password_reset_tokens (id, "tokenHash", "expiresAt", "usedAt", "userId")
       VALUES ($1, $2, $3, $4, $5)`,
      [`ctest${uid()}`, sha256(raw), new Date(Date.now() + expiresInMs), used ? new Date() : null, userId],
    );
    return raw;
  }

  it('forgot-password gives the same response for known and unknown emails', async () => {
    const user = await registerUser();
    const known = await post('/api/auth/forgot-password', { email: user.email });
    const unknown = await post('/api/auth/forgot-password', { email: `ghost-${uid()}@example.com` });
    expect(known.status).toBe(200);
    expect(known.body).toEqual(GENERIC);
    expect(unknown.status).toBe(200);
    expect(unknown.body).toEqual(GENERIC);
  });

  it('forgot-password stores one hashed, expiring token per user', async () => {
    const user = await registerUser();
    await post('/api/auth/forgot-password', { email: user.email.toUpperCase() });
    await post('/api/auth/forgot-password', { email: user.email });

    const rows = await eventually(async () => {
      const r = await sql(`SELECT * FROM password_reset_tokens WHERE "userId" = $1`, [user.id]);
      expect(r).toHaveLength(1);
      return r;
    });
    expect(rows[0].tokenHash).toMatch(/^[0-9a-f]{64}$/);
    expect(rows[0].usedAt).toBeNull();
    const ttl = new Date(rows[0].expiresAt).getTime() - Date.now();
    expect(ttl).toBeGreaterThan(55 * 60_000);
    expect(ttl).toBeLessThanOrEqual(60 * 60_000);
  });

  it('forgot-password requires an email', async () => {
    expectError(await post('/api/auth/forgot-password', {}), 400, 'Email is required');
  });

  it('reset-password sets a new password and burns the token', async () => {
    const user = await registerUser();
    const raw = await plantResetToken(user.id);

    const res = await post('/api/auth/reset-password', { token: raw, password: 'brand-new-password' });
    expect(res.status).toBe(200);
    expect(res.body).toEqual({ success: true, message: 'Password updated — you can now log in' });

    expect((await post('/api/auth/login', { email: user.email, password: 'brand-new-password' })).status).toBe(200);
    expect((await post('/api/auth/login', { email: user.email, password: user.password })).status).toBe(401);

    expectError(await post('/api/auth/reset-password', { token: raw, password: 'another-password' }), 400, INVALID_LINK);
  });

  it('reset-password rejects unknown, expired and used tokens', async () => {
    const user = await registerUser();
    const expired = await plantResetToken(user.id, { expiresInMs: -1000 });
    const used = await plantResetToken(user.id, { used: true });

    for (const token of ['f'.repeat(64), expired, used]) {
      expectError(await post('/api/auth/reset-password', { token, password: 'valid-password' }), 400, INVALID_LINK);
    }
  });

  it('reset-password validates input', async () => {
    expectError(await post('/api/auth/reset-password', { password: 'valid-password' }), 400, 'Reset token is required');
    expectError(await post('/api/auth/reset-password', { token: 123, password: 'valid-password' }), 400, 'Reset token is required');
    expectError(await post('/api/auth/reset-password', { token: 'abc', password: 'short' }), 400, 'Password must be at least 8 characters');
  });
});
