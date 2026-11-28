import { request } from '@playwright/test';
import { BASE, PASSWORD, USER } from './lib/env';
import { sweep } from './lib/cleanup';

/** Räumt die Testdaten wieder ab, auch wenn ein Test abgebrochen ist. */
export default async function globalTeardown() {
  const ctx = await request.newContext({ baseURL: BASE });
  const login = await ctx.post('/api/v1/auth/login', { data: { username: USER, password: PASSWORD } });
  if (login.ok()) {
    const me = (await login.json()) as { csrf_token: string };
    await sweep(ctx, { 'X-CSRF-Token': me.csrf_token }, 'e2e-');
    await ctx.post('/api/v1/auth/logout', { headers: { 'X-CSRF-Token': me.csrf_token }, data: {} });
  }
  await ctx.dispose();
}
