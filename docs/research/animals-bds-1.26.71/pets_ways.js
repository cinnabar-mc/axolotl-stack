// How many places a teleport tries, half blocks, incomplete ways, leads, mounts and where the walk ends.
import { attempt, each, far, pet, place, round } from './animals.js';
const S = {};
const RING = [];
for (let x = -4; x <= 4; x++) for (let z = -4; z <= 4; z++) if (Math.max(Math.abs(x), Math.abs(z)) === 4) RING.push([x, z]);
// The owner stands on a pillar; `n` places of the ring around it have a pillar too. The pet stands on one far off.
for (const n of [1, 3]) S[`tries ${n}`] = { repeat: 3, size: [32, 8, 32], build: (a) => {
  a.fill([16, 0, 16], [16, 3, 16], 'stone');
  for (let i = 0; i < n; i++) { const [x, z] = RING[(i * 11 + 3) % RING.length]; a.fill([16 + x, 0, 16 + z], [16 + x, 3, 16 + z], 'stone'); }
  a.fill([30, 0, 30], [30, 3, 30], 'stone');
}, run: async (a) => {
  const p = a.player([16, 4, 16], { label: 'owner' });
  const m = await pet(a, 'wolf', [30, 4, 30], p, 'pet', true);
  const lands = []; let since = a.t;
  for (let i = 0; i < 700; i++) {
    if (far(m.location, p.location) < 10) { lands.push(a.t - since); since = a.t; place(a, m, [30.5, 4, 30.5]); }
    await a.wait(1);
  }
  a.note('lands', lands);
} };
for (const [name, block, states, x] of [['snow 2', 'snow_layer', { height: 1 }, 16.5], ['snow 3', 'snow_layer', { height: 2 }, 16.5], ['snow 4', 'snow_layer', { height: 3 }, 16.5], ['off centre', null, null, 16.9]])
  S[`lands ${name}`] = { size: [32, 6, 32], build: (a) => { if (block) for (let i = 10; i <= 22; i += 2) for (let z = 10; z <= 22; z++) a.set([i, 0, z], block, states); }, run: async (a) => {
    const p = a.player([16, 0, 16], { label: 'owner' });
    place(a, p, [x, 0.6, block ? 16.5 : 16.2]);
    const m = await pet(a, 'wolf', [30, 0, 30], p, 'pet', true);
    const lands = []; let sent = false;
    for (let i = 0; i < 300; i++) {
      if (sent && far(m.location, p.location) < 12) { const l = a.local(m.location), o = a.local(p.location); lands.push([i, round(l[0]), round(l[1]), round(l[2]), o]); sent = false; }
      if (!sent) { place(a, m, [31.4, 0, 31.4]); sent = true; }
      await a.wait(1);
    }
    a.note('lands', lands);
  } };
const way = (act, { size = [32, 8, 16], ticks = 120, kind = 'wolf', build } = {}) => ({ size, build, run: async (a) => {
  const p = a.player([4, 0, 8], { label: 'owner' });
  const m = await pet(a, kind, [6, 0, 8], p, 'pet', kind === 'wolf');
  await act(a, p, m); a.note('off'); await a.wait(ticks);
} });
Object.assign(S, {
  'way wall across': way((a, p, m) => place(a, m, [16.5, 0, 8.5]), { build: (a) => a.fill([10, 0, 0], [10, 7, 15], 'stone') }),
  'way platform 3 up': way((a, p, m) => { place(a, p, [4.5, 3, 8.5]); place(a, m, [16.5, 0, 8.5]); }, { build: (a) => a.fill([0, 2, 2], [9, 2, 14], 'stone') }),
  'way ditch': way((a, p, m) => place(a, m, [16.5, 0, 8.5]), { build: (a) => a.fill([10, -3, 0], [12, -1, 15], 'air') }),
  'way water between': way((a, p, m) => place(a, m, [16.5, 0, 8.5]), { build: (a) => a.fill([9, -2, 0], [13, -1, 15], 'water') }),
  'way lead near': way(async (a, p, m) => { place(a, m, [17.5, 0, 8.5]); const c = a.spawn('armor_stand', [18, 0, 8], { label: 'holder' }); await a.wait(1); m.getComponent('minecraft:leashable').leashTo(c); }),
  'way lead far': way(async (a, p, m) => { m.triggerEvent('minecraft:on_calm'); place(a, m, [24.5, 0, 8.5]); const c = a.spawn('armor_stand', [25, 0, 8], { label: 'holder' }); m.getComponent('minecraft:leashable').leashTo(c); await a.wait(1); }),
  'way lead held by owner sits': way(async (a, p, m) => { p.interactWithEntity(m); await a.wait(3); m.getComponent('minecraft:leashable').leashTo(p); place(a, m, [11.9, 0, 8.5]); }),
  'way rides': way(async (a, p, m) => { place(a, m, [24.5, 0, 8.5]); const c = a.spawn('minecart', [24, 0, 8], { label: 'cart' }); await a.wait(2); a.note('ride', c.getComponent('minecraft:rideable').addRider(m)); }),
  'way owner walks': way(async (a, p, m) => { place(a, m, [15.5, 0, 8.5]); await a.wait(20); p.move(1, 0, 1); await a.wait(30); p.stopMoving(); }, { ticks: 100 }),
  'way owner jumps aside': way(async (a, p, m) => {
    for (let i = 0; i < 16; i++) { place(a, p, [16.5, 0, i % 2 ? 6.5 : 25.5]); if (i % 2 === 0) place(a, m, [16.5 + 12, 0, 16.5]); const at = a.t; await a.wait(17 + i); a.note('turn', at); }
  }, { size: [32, 6, 32], ticks: 5 }),
});
export const scenarios = S;
