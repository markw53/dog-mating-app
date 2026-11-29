import { describe, expect, it } from 'vitest';
import { FRONTEND_URL, get, request } from '../lib/api.ts';
import { expectError } from '../lib/shapes.ts';

describe('server basics', () => {
  it('GET / is the health check', async () => {
    const res = await get('/');
    expect(res.status).toBe(200);
    expect(res.body).toEqual({ message: 'Backend is running!' });
  });

  it('unknown routes return a JSON 404', async () => {
    expectError(await get('/api/does-not-exist'), 404, 'Route not found');
    expectError(await get('/nope'), 404, 'Route not found');
  });

  it('malformed JSON bodies are rejected with 400', async () => {
    const res = await request('POST', '/api/auth/login', { rawBody: '{"email": ' });
    expect(res.status).toBe(400);
    expect(res.body.success).toBe(false);
    expect(typeof res.body.message).toBe('string');
  });

  it('responds with JSON content type', async () => {
    const res = await get('/api/breeds');
    expect(res.headers.get('content-type')).toMatch(/^application\/json/);
  });
});

describe('CORS', () => {
  it('allows the configured frontend origin with credentials', async () => {
    const res = await get('/', { headers: { origin: FRONTEND_URL } });
    expect(res.headers.get('access-control-allow-origin')).toBe(FRONTEND_URL);
    expect(res.headers.get('access-control-allow-credentials')).toBe('true');
  });

  it('answers preflight requests for authenticated JSON calls', async () => {
    const res = await request('OPTIONS', '/api/dogs', {
      headers: {
        origin: FRONTEND_URL,
        'access-control-request-method': 'PUT',
        'access-control-request-headers': 'authorization,content-type',
      },
    });
    expect(res.status).toBeLessThan(300);
    expect(res.headers.get('access-control-allow-origin')).toBe(FRONTEND_URL);
    expect(res.headers.get('access-control-allow-credentials')).toBe('true');
    const methods = (res.headers.get('access-control-allow-methods') ?? '').toUpperCase();
    expect(methods).toContain('PUT');
    expect(methods).toContain('DELETE');
    const allowHeaders = (res.headers.get('access-control-allow-headers') ?? '').toLowerCase();
    expect(allowHeaders).toContain('authorization');
    expect(allowHeaders).toContain('content-type');
  });

  it('does not grant other origins', async () => {
    const res = await get('/', { headers: { origin: 'https://evil.example' } });
    expect(res.headers.get('access-control-allow-origin')).not.toBe('https://evil.example');
  });
});

describe('security headers', () => {
  it('sets the baseline hardening headers', async () => {
    const res = await get('/');
    expect(res.headers.get('x-content-type-options')).toBe('nosniff');
    expect(res.headers.get('x-frame-options')).toBe('SAMEORIGIN');
    expect(res.headers.get('strict-transport-security')).toMatch(/max-age=\d+/);
    expect(res.headers.get('content-security-policy')).toBeTruthy();
    expect(res.headers.get('x-powered-by')).toBeNull();
  });
});
