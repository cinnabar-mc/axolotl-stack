// Caravans of ten and twelve and what ends them; spitting llamas; what a hit does to one in a row.
import { attempt, save, spot, tame, value } from './lib.js';

const lead = (llama, to) => attempt(() => llama.getComponent('minecraft:leashable').leashTo(to));
const unlead = (llama) => attempt(() => llama.getComponent('minecraft:leashable').unleash());
const row = (count, then, { led = true, kind = 'llama', apart = 3, wide = [32, 6, 64] } = {}) => ({
  size: wide,
  run: async (a) => {
    const player = a.player([15, 0, 5]);
    const llamas = [];
    for (let i = 0; i < count; i++) llamas.push(await a.grown(kind, [12 + (i % 3) * 3, 0, 8 + Math.floor(i / 3) * apart], { label: 'llama' }));
    await a.wait(5);
    if (led) a.note('led', lead(llamas[0], player) !== undefined || 'asked');
    const rows = [];
    const see = async (ticks) => {
      for (let i = 0; i < ticks; i++) {
        if (a.t % 5 === 0) rows.push([a.t, spot(a, player, 1), ...llamas.map((l) => attempt(() => spot(a, l, 2)) ?? null)]);
        await a.wait(1);
      }
    };
    await see(60);
    player.lookAtLocation(a.at([16, 1, 200]));
    player.move(0, 1, 1);
    await see(140);
    player.stopMoving();
    await see(20);
    if (then) (then(a, { llamas, player }), a.note('then', a.t), player.lookAtLocation(a.at([16, 1, -200])), player.move(0, -1, 1), await see(160), player.stopMoving(), await see(20));
    a.note('rows', rows);
  },
});
const triggered = (a) => a;
const hitIn = (index) => (a, { llamas, player }) => llamas[index]?.applyDamage(1, { cause: 'entityAttack', damagingEntity: player });
// A llama hit by a player, or a wolf near by: when it spits, how hard, how far.
const spit = (kind, distance, { wall, target = 'player', hp } = {}) => ({
  size: [16, 8, 48],
  build: (a) => wall && a.fill([0, 0, 20], [15, 4, 20], 'stone'),
  run: async (a) => {
    const player = target === 'player' ? a.player([8, 0, 4 + distance]) : a.spawn(target, [8, 0, 4 + distance], { label: 'player' });
    const llama = await a.grown(kind, [8, 0, 4], { label: 'llama' });
    await a.wait(5);
    if (target === 'player') (llama.applyDamage(1, { cause: 'entityAttack', damagingEntity: player }), a.note('hit', a.t));
    const spits = [];
    for (let i = 0; i < 300; i++) {
      for (const s of a.dimension.getEntities({ type: 'minecraft:llama_spit', location: a.at([-20, -3, -20]), volume: { x: 60, y: 30, z: 100 } })) {
        const v = s.getVelocity();
        spits.push([a.t, s.id.slice(-4), ...spot(a, s, 3), ...[v.x, v.y, v.z].map((n) => Math.round(n * 1e4) / 1e4)]);
      }
      await a.wait(1);
    }
    a.note('spits', spits);
    a.note('ends', [spot(a, llama, 2), spot(a, player, 2)]);
  },
});
// One led llama and one behind it, which a teleport puts `blocks` back; then a hit on one whose row has ended.
const lost = (blocks) => ({
  size: [16, 6, 64],
  run: async (a) => {
    const player = a.player([8, 0, 60]);
    const [first, second] = [await a.grown('llama', [8, 0, 56], { label: 'llama' }), await a.grown('llama', [8, 0, 52], { label: 'llama' })];
    await a.wait(5);
    lead(first, player);
    await a.wait(60);
    const near = spot(a, second, 1);
    second.teleport({ ...second.location, z: first.location.z - blocks });
    const rows = [];
    for (let i = 0; i < 160; i++) (i % 10 === 0 && rows.push([a.t, spot(a, first, 1)[2], spot(a, second, 1)[2]]), await a.wait(1));
    a.note('lost', [blocks, near, rows]);
  },
});
const leftHit = {
  size: [16, 6, 32],
  run: async (a) => {
    const player = a.player([8, 0, 20]);
    const [first, second] = [await a.grown('llama', [8, 0, 14], { label: 'llama' }), await a.grown('llama', [8, 0, 10], { label: 'llama' })];
    await a.wait(5);
    lead(first, player);
    await a.wait(60);
    unlead(first);
    await a.wait(40);
    a.note('hit', a.t);
    second.applyDamage(1, { cause: 'entityAttack', damagingEntity: player });
    await a.wait(120);
  },
};
export const scenarios = {
  ...Object.fromEntries([15, 22, 25, 28, 34, 45].map((b) => [`lost ${b}`, lost(b)])), 'left and hit': { ...leftHit, repeat: 3 },
  'row 10': row(10), 'row 12': row(12), 'row unled': row(5, null, { led: false }),
  'row dropped': row(10, (a, { llamas }) => unlead(llamas[0])), 'row middle dies': row(10, (a, { llamas }) => llamas[5].kill()),
  'row middle led': row(10, (a, { llamas, player }) => lead(llamas[5], player)), 'row head dies': row(6, (a, { llamas }) => llamas[0].kill()),
  'row middle hit': row(6, hitIn(3)), 'row first hit': row(4, hitIn(0)), 'row traders': row(6, null, { kind: 'trader_llama' }), 'row far': row(4, null, { apart: 8 }),
  ...Object.fromEntries([2, 8, 15, 25, 38].map((d) => [`spit ${d}`, spit('llama', d)])), 'spit trader': spit('trader_llama', 8), 'spit wall': spit('llama', 25, { wall: true }),
  'spit wolf': spit('llama', 10, { target: 'wolf' }), 'spit wolf far': spit('llama', 20, { target: 'wolf' }),
};
