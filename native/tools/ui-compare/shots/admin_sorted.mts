/**
 * `admin-users` with the account list in the order the server answers it. The original's own shot
 * stubs `/admin/users` in a hand-picked order (shots, kate, bob, ida); both servers sort by login
 * id, so a real server cannot reproduce that order. rust/tools/ui-compare compares this variant,
 * where the stub sorts like the server does and the pictures differ only in what is drawn.
 */
import { type Shot } from '../lib.mts';
import { shots as adminShots } from './admin.mts';

const SORT = `{
  const f = window.fetch;
  window.fetch = async (i, n) => {
    const r = await f(i, n);
    const path = new URL(typeof i === 'string' ? i : i.url, location.href).pathname;
    if (path !== '/admin/users' || ((n && n.method) || 'GET') !== 'GET') return r;
    const j = await r.json();
    j.users.sort((a, b) => (a.userId < b.userId ? -1 : 1));
    return new Response(JSON.stringify(j), { status: 200, headers: { 'Content-Type': 'application/json' } });
  };
}`;

const base = adminShots.find((s) => s.name === 'admin-users')!;

export const shots: Shot[] = [{ ...base, name: 'admin-users-sorted', initScript: `${base.initScript}\n${SORT}` }];
