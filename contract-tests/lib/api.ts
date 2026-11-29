import { inject } from 'vitest';

export const API_URL = inject('apiUrl');
export const JWT_SECRET = inject('jwtSecret');
export const FRONTEND_URL = inject('frontendUrl');

export interface ApiResponse<T = any> {
  status: number;
  body: T;
  headers: Headers;
  text: string;
}

export interface RequestOptions {
  token?: string;
  body?: unknown;
  /** Client IP the server should see (via X-Forwarded-For). Random by default. */
  ip?: string;
  headers?: Record<string, string>;
  /** Send `body` as-is instead of JSON-encoding it */
  rawBody?: string;
}

// The server trusts one proxy hop (Railway), so it derives the client IP from
// X-Forwarded-For. Giving every request a fresh IP keeps the per-IP rate
// limiters out of the way of the functional tests; rate-limit.test.ts pins
// an IP on purpose.
let ipCounter = 0;
export function uniqueIp(): string {
  ipCounter++;
  const n = (process.pid * 1000 + ipCounter) % 16_777_216;
  return `10.${(n >> 16) & 255}.${(n >> 8) & 255}.${n & 255}`;
}

export async function request<T = any>(
  method: string,
  path: string,
  opts: RequestOptions = {},
): Promise<ApiResponse<T>> {
  const headers: Record<string, string> = {
    'x-forwarded-for': opts.ip ?? uniqueIp(),
    ...opts.headers,
  };
  if (opts.token) headers.authorization = `Bearer ${opts.token}`;

  let body: string | undefined;
  if (opts.rawBody !== undefined) {
    body = opts.rawBody;
    headers['content-type'] ??= 'application/json';
  } else if (opts.body !== undefined) {
    body = JSON.stringify(opts.body);
    headers['content-type'] = 'application/json';
  }

  const res = await fetch(API_URL + path, { method, headers, body });
  const text = await res.text();
  let parsed: any;
  try {
    parsed = text ? JSON.parse(text) : undefined;
  } catch {
    parsed = undefined;
  }
  return { status: res.status, body: parsed, headers: res.headers, text };
}

export const get = <T = any>(path: string, opts?: RequestOptions) => request<T>('GET', path, opts);
export const post = <T = any>(path: string, body?: unknown, opts?: RequestOptions) =>
  request<T>('POST', path, { ...opts, body });
export const put = <T = any>(path: string, body?: unknown, opts?: RequestOptions) =>
  request<T>('PUT', path, { ...opts, body });
export const del = <T = any>(path: string, opts?: RequestOptions) => request<T>('DELETE', path, opts);
