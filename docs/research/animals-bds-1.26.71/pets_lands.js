// Where a pet lands beside its owner, and what keeps it from coming.
import { attempt, each, far, pet, place, round } from './animals.js';
const S = {};
for (const kind of ['wolf', 'cat']) for (const [n, dx, dz] of [['16.2', 16.2, 0], ['16.5', 16.5, 0], ['16.8', 16.8, 0], ['12,12', 12, 12], ['11,11', 11, 11]])
  S[`edge ${kind} ${n}`] = { size: [32, 6, 16], run: async (a) => {
    const p = a.player([4, 0, 1], { label: 'owner' });
    const m = await pet(a, kind, [6, 0, 1], p, 'pet', kind === 'wolf');
    a.note('off'); place(a, m, [4.5 + dx, 0, 1.5 + dz]);
    await a.wait(40);
  } };
// The pet is sent off again and again. `floor` prepares the 13 x 13 blocks around the owner.
const many = (kind, floor, { at = [16, 0, 16], ticks = 240 } = {}) => ({ size: [32, 8, 32], build: (a) => floor?.(a), run: async (a) => {
  const p = a.player(at, { label: 'owner' });
  if (at[1]) p.teleport(a.middle(at));
  const m = await pet(a, kind, [30, 0, 30], p, 'pet', kind === 'wolf');
  const lands = [];
  let sent = false;
  for (let i = 0; i < ticks; i++) {
    const d = far(m.location, p.location);
    if (sent && d < 12) { const l = a.local(m.location), o = a.local(p.location); lands.push([i, round(l[0] - o[0]), round(l[1] - o[1]), round(l[2] - o[2])]); sent = false; }
    if (!sent) { place(a, m, [31.4, 0, 31.4]); sent = i; }
    await a.wait(1);
  }
  a.note('lands', lands);
} });
const rows = (name) => (a) => { for (let x = 10; x <= 22; x += 2) a.fill([x, 0, 10], [x, 0, 22], name); };
Object.assign(S, {
  'lands wolf': many('wolf'), 'lands cat': many('cat'),
  'lands stone rows': many('wolf', rows('stone')),
  'lands slab rows': many('wolf', rows('smooth_stone_slab')),
  'lands carpet rows': many('wolf', rows('white_carpet')),
  'lands water rows': many('wolf', (a) => { for (let x = 10; x <= 22; x += 2) a.fill([x, -1, 10], [x, -1, 22], 'water'); }),
  'lands magma rows': many('wolf', (a) => { for (let x = 10; x <= 22; x += 2) a.fill([x, -1, 10], [x, -1, 22], 'magma'); }),
  'lands leaves rows': many('wolf', (a) => { for (let x = 10; x <= 22; x += 2) a.fill([x, -1, 10], [x, -1, 22], 'oak_leaves'); }),
  'lands pits': many('wolf', (a) => { for (let x = 10; x <= 22; x += 2) a.fill([x, -2, 10], [x, -1, 22], 'air'); }),
  'lands ceiling': many('wolf', (a) => { for (let x = 10; x <= 22; x += 2) a.fill([x, 1, 10], [x, 1, 22], 'stone'); a.set([16, 1, 16], 'air'); }),
  'lands owner on pillar 3': many('wolf', (a) => a.fill([16, 0, 16], [16, 2, 16], 'stone'), { at: [16, 3, 16] }),
  'lands owner on pillar 1': many('wolf', (a) => a.fill([16, 0, 16], [16, 0, 16], 'stone'), { at: [16, 1, 16] }),
  'lands owner in water': many('wolf', (a) => a.fill([12, -2, 12], [20, -1, 20], 'water'), { at: [16, -1, 16] }),
  'lands owner in big water': many('wolf', (a) => a.fill([8, -1, 8], [24, -1, 24], 'water'), { at: [16, -1, 16] }),
});
const stay = (kind, act, d = 20) => ({ size: [32, 6, 16], run: async (a) => {
  const p = a.player([4, 0, 8], { label: 'owner' });
  const m = await pet(a, kind, [6, 0, 8], p, 'pet', kind === 'wolf');
  await act(a, p, m); await a.wait(5);
  if (m.isValid) { a.note('off'); place(a, m, [4.5 + d, 0, 8.5]); }
  await a.wait(80);
} });
for (const kind of ['wolf', 'cat']) Object.assign(S, {
  [`owner dead ${kind}`]: stay(kind, (a, p) => p.kill()),
  [`owner dead near ${kind}`]: stay(kind, (a, p) => p.kill(), 12),
  [`owner spectator ${kind}`]: stay(kind, (a, p) => p.setGameMode('Spectator')),
  [`owner spectator near ${kind}`]: stay(kind, (a, p) => p.setGameMode('Spectator'), 12),
  [`owner invisible ${kind}`]: stay(kind, (a, p) => p.addEffect('invisibility', 400), 12),
  [`owner high ${kind}`]: stay(kind, (a, p) => { p.setGameMode('Creative'); p.fly(); p.teleport(a.middle([4, 12, 8])); }, 6),
  [`pet walled in ${kind}`]: stay(kind, (a) => { for (const [x, z] of [[15, 8], [17, 8], [16, 7], [16, 9]]) a.fill([x, 0, z], [x, 2, z], 'glass'); a.set([16, 2, 8], 'glass'); }, 12),
  [`pet leashed ${kind}`]: stay(kind, (a, p, m) => { const pole = a.spawn('cow', [24, 0, 12]); m.getComponent('minecraft:leashable').leashTo(pole); }, 20),
  [`pet leashed near ${kind}`]: stay(kind, (a, p, m) => { const pole = a.spawn('cow', [16, 0, 12]); m.getComponent('minecraft:leashable').leashTo(pole); }, 12),
  [`pet rides ${kind}`]: stay(kind, (a, p, m) => { const boat = a.spawn('minecart', [24, 0, 8]); a.note('ride', boat.getComponent('minecraft:rideable').addRider(m)); }, 20),
});
export const scenarios = S;
