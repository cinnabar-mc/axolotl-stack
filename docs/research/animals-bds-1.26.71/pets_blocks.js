// On, in and under which blocks a pet's teleport lands, how far off by kind and by goal, and how late a fight may start.
import { attempt, each, far, pet, place, round } from './animals.js';
const S = {};
const RING = [];
for (let x = -4; x <= 4; x++) for (let z = -4; z <= 4; z++) if (Math.max(Math.abs(x), Math.abs(z)) === 4) RING.push([5 + x, 5 + z]);
// The pet stands walled in 14 blocks off: it finds no way and has to teleport. Every place of the ring has `block` at `y`.
const lands = (y, block, states) => ({ build: (a) => {
  for (const [x, z] of [[14, 14], [14, 15], [15, 14]]) a.fill([x, 0, z], [x, 2, z], 'glass'); a.set([15, 2, 15], 'glass');
  for (const [x, z] of RING) a.set([x, y, z], block, states);
}, run: async (a) => {
  const p = a.player([5, 0, 5], { label: 'owner' });
  const m = await a.grown('wolf', [15, 0, 15], { label: 'pet' });
  m.getComponent('minecraft:tameable').tame(p);
  const from = a.t; const came = await a.until(() => far(m.location, p.location) < 9, 30);
  a.note('came', came ? [a.t - from, ...a.local(m.location)] : null);
} });
for (const [b, s] of [['stone'], ['grass_block'], ['dirt'], ['sand'], ['glass'], ['ice'], ['packed_ice'], ['oak_leaves'], ['magma'], ['soul_sand'], ['farmland'], ['grass_path'], ['oak_fence'], ['cobblestone_wall'], ['smooth_stone_slab'], ['smooth_stone_slab', { 'minecraft:vertical_half': 'top' }], ['oak_stairs'], ['water'], ['lava'], ['cactus'], ['honey_block'], ['slime'], ['chest'], ['hopper'], ['campfire'], ['air'], ['powder_snow'], ['barrier'], ['mud'], ['oak_trapdoor'], ['iron_bars'], ['glowstone'], ['scaffolding'], ['bed'], ['composter'], ['anvil'], ['snow'], ['lantern'], ['enchanting_table'], ['daylight_detector'], ['carved_pumpkin'], ['tnt'], ['observer'], ['piston'], ['moss_block'], ['azalea'], ['end_rod'], ['cauldron'], ['sulfur']])
  S[`below ${b}${s ? ` ${Object.values(s)}` : ''}`] = lands(-1, b, s);
for (const [b, s] of [['short_grass'], ['tall_grass'], ['dandelion'], ['torch'], ['fire'], ['web'], ['water'], ['lava'], ['white_carpet'], ['snow_layer', { height: 3 }], ['snow_layer', { height: 6 }], ['smooth_stone_slab'], ['oak_leaves'], ['glass'], ['oak_fence'], ['oak_trapdoor'], ['oak_pressure_plate'], ['rail'], ['wheat'], ['sweet_berry_bush'], ['wither_rose'], ['redstone_wire'], ['stone_button'], ['ladder'], ['vine'], ['cactus'], ['powder_snow'], ['campfire'], ['waterlily'], ['flower_pot'], ['sapling'], ['standing_sign'], ['cake'], ['end_rod'], ['wooden_door'], ['moss_carpet'], ['light_block'], ['structure_void'], ['lever'], ['deadbush'], ['candle'], ['bed'], ['scaffolding'], ['bamboo_sapling'], ['azalea']])
  S[`in ${b}${s ? ` ${Object.values(s)}` : ''}`] = lands(0, b, s);
for (const [b, s] of [['stone'], ['glass'], ['oak_leaves'], ['smooth_stone_slab'], ['smooth_stone_slab', { 'minecraft:vertical_half': 'top' }], ['web'], ['torch'], ['water'], ['oak_fence'], ['white_carpet']])
  S[`over ${b}${s ? ` ${Object.values(s)}` : ''}`] = lands(1, b, s);
const many = (kind) => ({ size: [32, 6, 32], run: async (a) => {
  const p = a.player([16, 0, 16], { label: 'owner' }); const m = await pet(a, kind, [30, 0, 30], p, 'pet', kind === 'wolf');
  const out = []; let sent = false;
  for (let i = 0; i < 200; i++) {
    if (sent && far(m.location, p.location) < 12) { const l = a.local(m.location); out.push([i, round(l[0] - 16.5), l[1], round(l[2] - 16.5)]); sent = false; }
    if (!sent) { place(a, m, [31.4, 0, 31.4]); sent = true; }
    await a.wait(1);
  }
  a.note('lands', out);
} });
S['many parrot'] = many('parrot'); S['many cat'] = many('cat');
// Panicking a while after the taming: how long until it teleports, and where to.
for (const kind of ['wolf', 'cat']) S[`panics ${kind}`] = { repeat: 4, size: [32, 6, 32], run: async (a) => {
  const p = a.player([8, 0, 8], { label: 'owner' }); const m = await pet(a, kind, [10, 0, 8], p, 'pet', kind === 'wolf');
  m.addEffect('resistance', 9999, { amplifier: 3 }); const out = [];
  for (let i = 0; i < 6; i++) {
    m.getComponent('minecraft:health').resetToMaxValue(); await a.wait(25 + 7 * i);
    place(a, m, [20.5, 0, 18.5]); m.applyDamage(5, { cause: 'fire' }); const from = a.t; let last = far(m.location, p.location); let hit = null;
    for (let j = 0; j < 50 && !hit; j++) { await a.wait(1); const d = far(m.location, p.location); if (Math.abs(d - last) > 3) { const l = a.local(m.location); hit = [a.t - from, a.t, round(last), round(l[0] - 8.5), round(l[2] - 8.5)]; } last = d; }
    out.push(hit ?? [null, round(last)]);
  }
  a.note('out', out);
} };
// A fight, then the owner goes away.
for (const d of [14, 18, 22, 26, 30]) S[`leaves the fight ${d}`] = { size: [48, 6, 16], run: async (a) => {
  const p = a.player([4, 0, 8], { label: 'owner' }); const m = await pet(a, 'wolf', [4, 0, 6], p, 'pet', true); const f = await a.grown('iron_golem', [8, 0, 8], { label: 'foe' });
  f.addEffect('slowness', 4000, { amplifier: 9 }); f.addEffect('weakness', 4000, { amplifier: 9 }); f.addEffect('resistance', 4000, { amplifier: 3 }); m.addEffect('resistance', 4000, { amplifier: 4 }); p.attackEntity(f); await a.wait(40); place(a, p, [8.5 + d, 0, 8.5]); a.note('off'); await a.wait(70);
} };
for (const n of [57, 60, 70, 90, 150, 240]) S[`stands ${n} after`] = { repeat: 3, run: async (a) => {
  const p = a.player([3, 0, 8], { label: 'owner' }); const m = await pet(a, 'wolf', [2, 0, 5], p, 'pet', true); const f = await a.grown('cow', [12, 0, 8], { label: 'foe' });
  p.interactWithEntity(m); await a.wait(5); a.note('hit'); p.attackEntity(f); await a.wait(n); a.note('stand', p.interactWithEntity(m)); await a.wait(40);
} };
export const scenarios = S;
