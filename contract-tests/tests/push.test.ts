import { describe, expect, it } from 'vitest';
import { get, post } from '../lib/api.ts';
import { sql } from '../lib/db.ts';
import { registerUser, uid } from '../lib/fixtures.ts';
import { expectError, UNAUTHORIZED } from '../lib/shapes.ts';

// The suite runs the server with VAPID keys unset, so web push is disabled.
// Nothing here makes the server deliver a push, so no outbound calls happen.

const subscription = () => ({
  endpoint: `https://push.example.com/send/${uid()}`,
  keys: { p256dh: `p256-${uid()}`, auth: `auth-${uid()}` },
});

const rowsFor = (table: string, col: string, value: string) =>
  sql(`SELECT * FROM ${table} WHERE ${col} = $1`, [value]);

describe('GET /api/push/config', () => {
  it('reports push as disabled when VAPID keys are not configured', async () => {
    const u = await registerUser();
    const res = await get('/api/push/config', { token: u.token });
    expect(res.status).toBe(200);
    expect(res.body).toEqual({ success: true, enabled: false, publicKey: null });
  });
});

describe('web push subscriptions', () => {
  it('stores a subscription for the caller', async () => {
    const u = await registerUser();
    const sub = subscription();
    const res = await post('/api/push/subscribe', sub, { token: u.token });
    expect(res.status).toBe(201);
    expect(res.body).toEqual({ success: true });

    const rows = await rowsFor('push_subscriptions', 'endpoint', sub.endpoint);
    expect(rows).toHaveLength(1);
    expect(rows[0]).toMatchObject({ userId: u.id, p256dh: sub.keys.p256dh, auth: sub.keys.auth });
  });

  it('re-subscribing the same endpoint moves it to the current user and refreshes keys', async () => {
    const [a, b] = await Promise.all([registerUser(), registerUser()]);
    const sub = subscription();
    await post('/api/push/subscribe', sub, { token: a.token });
    await post('/api/push/subscribe', { ...sub, keys: { p256dh: 'new-p', auth: 'new-a' } }, { token: b.token });

    const rows = await rowsFor('push_subscriptions', 'endpoint', sub.endpoint);
    expect(rows).toHaveLength(1);
    expect(rows[0]).toMatchObject({ userId: b.id, p256dh: 'new-p', auth: 'new-a' });
  });

  it.each([
    [{}],
    [{ endpoint: 'http://insecure.example.com/x', keys: { p256dh: 'p', auth: 'a' } }],
    [{ endpoint: 'https://push.example.com/x', keys: { p256dh: 'p' } }],
    [{ endpoint: 'https://push.example.com/x' }],
    [{ endpoint: 42, keys: { p256dh: 'p', auth: 'a' } }],
  ])('rejects invalid subscription %j', async (body) => {
    const u = await registerUser();
    expectError(await post('/api/push/subscribe', body, { token: u.token }), 400, 'Invalid subscription');
  });

  it("unsubscribes only the caller's own subscription", async () => {
    const [a, b] = await Promise.all([registerUser(), registerUser()]);
    const sub = subscription();
    await post('/api/push/subscribe', sub, { token: a.token });

    const byOther = await post('/api/push/unsubscribe', { endpoint: sub.endpoint }, { token: b.token });
    expect(byOther.status).toBe(200);
    expect(byOther.body).toEqual({ success: true });
    expect(await rowsFor('push_subscriptions', 'endpoint', sub.endpoint)).toHaveLength(1);

    expect((await post('/api/push/unsubscribe', { endpoint: sub.endpoint }, { token: a.token })).body).toEqual({ success: true });
    expect(await rowsFor('push_subscriptions', 'endpoint', sub.endpoint)).toHaveLength(0);
  });

  it('unsubscribing an unknown endpoint still succeeds', async () => {
    const u = await registerUser();
    expect((await post('/api/push/unsubscribe', { endpoint: 'https://nope.example.com' }, { token: u.token })).body)
      .toEqual({ success: true });
  });

  it('unsubscribe requires an endpoint', async () => {
    const u = await registerUser();
    expectError(await post('/api/push/unsubscribe', {}, { token: u.token }), 400, 'Endpoint is required');
  });
});

describe('Expo device tokens', () => {
  it('registers Expo and legacy Exponent tokens', async () => {
    const u = await registerUser();
    for (const token of [`ExponentPushToken[${uid()}]`, `ExpoPushToken[${uid()}]`]) {
      const res = await post('/api/push/device-token', { token }, { token: u.token });
      expect(res.status).toBe(201);
      expect(res.body).toEqual({ success: true });
      expect((await rowsFor('device_push_tokens', 'token', token))[0].userId).toBe(u.id);
    }
    // Leave no tokens behind: a later push to this user would call Expo
    await sql(`DELETE FROM device_push_tokens WHERE "userId" = $1`, [u.id]);
  });

  it('moves a re-registered token to the current user', async () => {
    const [a, b] = await Promise.all([registerUser(), registerUser()]);
    const token = `ExponentPushToken[${uid()}]`;
    await post('/api/push/device-token', { token }, { token: a.token });
    await post('/api/push/device-token', { token }, { token: b.token });
    const rows = await rowsFor('device_push_tokens', 'token', token);
    expect(rows).toHaveLength(1);
    expect(rows[0].userId).toBe(b.id);
    await sql(`DELETE FROM device_push_tokens WHERE token = $1`, [token]);
  });

  it.each([[{}], [{ token: 'abc' }], [{ token: 'ExponentPushToken[]' }], [{ token: 123 }]])(
    'rejects invalid token %j',
    async (body) => {
      const u = await registerUser();
      expectError(await post('/api/push/device-token', body, { token: u.token }), 400, 'Invalid device token');
    },
  );

  it("removes only the caller's own token", async () => {
    const [a, b] = await Promise.all([registerUser(), registerUser()]);
    const token = `ExponentPushToken[${uid()}]`;
    await post('/api/push/device-token', { token }, { token: a.token });

    expect((await post('/api/push/device-token/remove', { token }, { token: b.token })).body).toEqual({ success: true });
    expect(await rowsFor('device_push_tokens', 'token', token)).toHaveLength(1);

    const res = await post('/api/push/device-token/remove', { token }, { token: a.token });
    expect(res.status).toBe(200);
    expect(res.body).toEqual({ success: true });
    expect(await rowsFor('device_push_tokens', 'token', token)).toHaveLength(0);
  });

  it('remove requires a token', async () => {
    const u = await registerUser();
    expectError(await post('/api/push/device-token/remove', {}, { token: u.token }), 400, 'Token is required');
  });
});

describe('push routes require authentication', () => {
  it.each([
    ['GET', '/api/push/config'],
    ['POST', '/api/push/subscribe'],
    ['POST', '/api/push/unsubscribe'],
    ['POST', '/api/push/device-token'],
    ['POST', '/api/push/device-token/remove'],
  ])('%s %s', async (method, path) => {
    expectError(method === 'GET' ? await get(path) : await post(path, {}), 401, UNAUTHORIZED);
  });
});
