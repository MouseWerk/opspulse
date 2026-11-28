import type { APIRequestContext } from '@playwright/test';

type Row = Record<string, unknown> & { id: number };

/** Löscht alles, dessen Name mit dem Präfix beginnt. Läuft vor dem Setup und im Teardown. */
export async function sweep(ctx: APIRequestContext, headers: Record<string, string>, prefix: string) {
  const list = async (path: string): Promise<Row[]> => {
    const r = await ctx.get('/api/v1' + path);
    if (!r.ok()) return [];
    const body = (await r.json()) as unknown;
    if (Array.isArray(body)) return body as Row[];
    const items = (body as { items?: Row[] }).items;
    return Array.isArray(items) ? items : [];
  };
  const del = (path: string) => ctx.delete('/api/v1' + path, { headers });
  const mine = (v: unknown) => typeof v === 'string' && v.startsWith(prefix);

  // Reihenfolge: erst, was auf anderes zeigt.
  for (const r of await list('/alert-rules')) if (mine(r.name)) await del('/alert-rules/' + r.id);
  for (const r of await list('/relay/routes')) if (mine(r.source_name) || mine(r.target_name)) await del('/relay/routes/' + r.id);
  for (const r of await list('/relay/sources')) if (mine(r.name)) await del('/relay/sources/' + r.id);
  for (const r of await list('/relay/targets')) if (mine(r.name)) await del('/relay/targets/' + r.id);
  for (const r of await list('/heartbeats')) if (mine(r.name)) await del('/heartbeats/' + r.id);
  for (const r of await list('/tls')) if (mine(r.name)) await del('/tls/' + r.id);
  for (const r of await list('/drift')) if (mine(r.label)) await del('/drift/' + r.id);
  for (const r of await list('/files')) if (mine(r.original_name)) await del('/files/' + r.id);
  for (const r of await list('/caddy/routes')) if (mine(r.domain)) await del('/caddy/routes/' + r.id);
  for (const r of await list('/users')) if (mine(r.username)) await del('/users/' + r.id);
  for (const r of await list('/systemd/managed')) if (mine(r.display_name)) await del('/systemd/managed/' + r.id);
}
