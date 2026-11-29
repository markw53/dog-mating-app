import { describe, expect, it } from 'vitest';
import { get, post } from '../lib/api.ts';
import { registerUser } from '../lib/fixtures.ts';

// Limits are per client IP, taken from X-Forwarded-For (one trusted proxy
// hop). Each test pins its own IP so it starts from a fresh window.
const TOO_MANY = { success: false, message: 'Too many requests, please try again later' };

describe('credential endpoint limiter (20 per 15 min per IP)', () => {
  it('blocks the 21st login attempt from one IP', async () => {
    const ip = '192.0.2.10';
    for (let i = 1; i <= 20; i++) {
      const res = await post('/api/auth/login', { email: 'nobody@example.com', password: 'wrong-pass' }, { ip });
      expect(res.status, `attempt ${i}`).toBe(401);
    }
    const blocked = await post('/api/auth/login', { email: 'nobody@example.com', password: 'wrong-pass' }, { ip });
    expect(blocked.status).toBe(429);
    expect(blocked.body).toEqual(TOO_MANY);
  });

  it('shares one budget across login, register and password reset', async () => {
    const ip = '192.0.2.11';
    for (let i = 0; i < 5; i++) {
      await post('/api/auth/login', { email: 'a@example.com', password: 'x' }, { ip });
      await post('/api/auth/register', { email: 'bad' }, { ip });
      await post('/api/auth/forgot-password', {}, { ip });
      await post('/api/auth/reset-password', {}, { ip });
    }
    expect((await post('/api/auth/forgot-password', { email: 'a@example.com' }, { ip })).status).toBe(429);
  });

  it('does not count other IPs', async () => {
    const ip = '192.0.2.12';
    for (let i = 0; i < 20; i++) await post('/api/auth/login', { email: 'a@example.com', password: 'x' }, { ip });
    expect((await post('/api/auth/login', { email: 'a@example.com', password: 'x' }, { ip: '192.0.2.13' })).status).toBe(401);
  });

  it('does not apply to routine authenticated routes like /auth/me', async () => {
    const ip = '192.0.2.14';
    const u = await registerUser();
    for (let i = 0; i < 25; i++) {
      expect((await get('/api/auth/me', { token: u.token, ip })).status).toBe(200);
    }
  });

  it('advertises the limit with standard RateLimit headers', async () => {
    const res = await post('/api/auth/login', { email: 'a@example.com', password: 'x' }, { ip: '192.0.2.15' });
    // draft-6 style headers; the general API limiter (300) is evaluated last,
    // so either may win — just check they're present and numeric
    expect(Number(res.headers.get('ratelimit-limit'))).toBeGreaterThan(0);
    expect(Number(res.headers.get('ratelimit-remaining'))).toBeGreaterThanOrEqual(0);
    expect(Number(res.headers.get('ratelimit-reset'))).toBeGreaterThan(0);
  });
});

describe('general API limiter (300 per 15 min per IP)', () => {
  it('blocks the 301st API request from one IP', async () => {
    const ip = '192.0.2.20';
    const batch = (n: number) => Promise.all(Array.from({ length: n }, () => get('/api/breeds?limit=1', { ip })));
    const first = await batch(300);
    expect(first.every((r) => r.status === 200)).toBe(true);

    const blocked = await get('/api/breeds?limit=1', { ip });
    expect(blocked.status).toBe(429);
    expect(blocked.body).toEqual(TOO_MANY);

    // The health check is outside /api and never limited
    expect((await get('/', { ip })).status).toBe(200);
  });
});
