// For #211: a conduit in a tank with more and more of its frame: whom it gives conduit power, how often, how long and how
// far, wet and dry, and what it attacks.
import { world } from '@minecraft/server';

const P = 'BDSSweep';
const W = 'BDSWatch';
export const options = { players: [P, W], stand: [[8.5, -60, 2.5], [8.5, -60, 1.5]], settle: 60, first: [8, 8], time: 'midnight', rules: ['naturalregeneration false'] };
export const scenarios = {};
const hurts = [];
world.afterEvents.entityHurt.subscribe(({ hurtEntity, damage, damageSource }) => hurts.push([hurtEntity.id, [Math.round(damage * 100) / 100, damageSource.cause, damageSource.damagingEntity?.typeId ?? '']]));
const FRAME = [];
for (let x = -2; x <= 2; x++) for (let y = -2; y <= 2; y++) for (let z = -2; z <= 2; z++)
  if ([x, y, z].includes(0) && Math.max(Math.abs(x), Math.abs(y), Math.abs(z)) === 2 && [[x, y], [y, z], [x, z]].some(([a, b], i) => [z, x, y][i] === 0 && Math.max(Math.abs(a), Math.abs(b)) === 2)) FRAME.push([x, y, z]);
let shift = 0;
const power = (c, name) => c.player(name).getEffects().find((e) => e.typeId.endsWith('conduit_power'));
const tank = (c, count, block = 'prismarine') => {
  c.fill([-5, 0, -5], [5, 10, 5], 'glass').fill([-4, 1, -4], [4, 10, 4], 'air').fill([-4, 1, -4], [4, 9, 4], 'water');
  for (const [x, y, z] of FRAME.slice(0, count)) c.set([x, y + 5, z], block);
  c.set([0, 5, 0], 'conduit');
};
const scene = (name, ticks, at, more) => {
  const start = shift;
  shift += ticks + 2;
  scenarios[name] = {
    origin: [8, -60, 24],
    shift: start,
    ticks,
    at,
    each(c, t) {
      for (const who of [P, W]) {
        const now = power(c, who);
        c.change(`${who} has`, now ? now.amplifier : 'none');
        if (now && now.duration > (c[who] ?? 0)) c.note(`${who} given`, now.duration);
        c[who] = now?.duration;
      }
      more?.(c, t);
    },
  };
};
const places = (c) => {
  [P, W].forEach((who) => c.run(`effect ${who} clear`, false));
  c.run(`effect ${P} water_breathing infinite 0 true`);
  // One in the water beside the frame, one dry on the tank's edge.
  c.run(`tp ${P} ${c.at([3, 2, 3]).x + 0.5} ${c.at([3, 2, 3]).y} ${c.at([3, 2, 3]).z + 0.5}`);
  c.run(`tp ${W} ${c.at([5, 11, 5]).x + 0.5} ${c.at([5, 11, 5]).y} ${c.at([5, 11, 5]).z + 0.5}`);
};
for (const [count, block] of [[15, 'prismarine'], [16, 'prismarine'], [16, 'sea_lantern'], [16, 'dark_prismarine'], [16, 'prismarine_bricks'], [16, 'prismarine_slab'], [41, 'prismarine'], [42, 'prismarine']])
  scene(`${count} of ${block}`, 150, { 0: (c) => (tank(c, count, block), places(c)) });
scene('16, a cell of the middle dry', 150, { 0: (c) => (tank(c, 16), places(c), c.set([1, 5, 1], 'stone')) });
scene('16, rain on the dry player', 200, { 0: (c) => (tank(c, 16), places(c), c.run('weather rain 1000')), 198: (c) => c.run('weather clear') });
// How far: the second player in a puddle of its own.
for (const [count, reach] of [[16, 32], [21, 48], [28, 64], [42, 96]])
  scene(`${count}, how far`, 660, {
    0: (c) => (tank(c, count), places(c)),
    ...Object.fromEntries([-1.5, -0.5, 0, 0.5, 1.5].map((more, i) => [100 + i * 110, (c) => {
      const far = [reach + more, 5, 0];
      const { x, y, z } = c.at(far);
      c.run(`effect ${W} clear`, false);
      c.run(`tp ${W} ${x + 0.5} ${y} ${z + 0.5}`);
      c.step = { x: x + 0.5, y, z: z + 0.5 };
      c.note('event', `the second player ${reach + more} from the middle, in water`);
    }])),
  }, (c, t) => {
    if (!c.step) return;
    const { x, y, z } = c.step;
    const [i, k] = [Math.floor(x), Math.floor(z)];
    // The puddle, once its chunk is there, and the player back in it: it fell meanwhile.
    if ((t - 100) % 110 === 25) {
      c.run(`fill ${i - 1} ${y - 1} ${k - 1} ${i + 1} ${y + 1} ${k + 1} glass`, false);
      c.run(`fill ${i} ${y} ${k} ${i} ${y + 1} ${k} water`, false);
    }
    if ((t - 100) % 110 === 27) c.run(`tp ${W} ${x} ${y} ${z}`);
    if ((t - 100) % 110 === 100) c.note('stands', [c.player(W).isInWater, Math.round((c.player(W).location.x - c.origin.x) * 100) / 100, Math.round((c.player(W).location.y - c.origin.y) * 100) / 100]);
  });
// What it hits: mobs in its water and beside it, with 41 and with 42.
for (const count of [41, 42])
  scene(`${count}, among mobs`, 700, {
    0: (c) => (tank(c, count), places(c)),
    60(c) {
      c.mobs = [['drowned', [3, 1, 0]], ['guardian', [-3, 1, 0]], ['cow', [0, 1, 3]], ['salmon', [0, 1, -3]], ['zombie', [7, 0, 0]], ['drowned', [3, 1, -3]]].map(([kind, at], i) => {
        const one = c.dimension.spawnEntity(`minecraft:${kind}`, { x: c.at(at).x + 0.5, y: c.at(at).y, z: c.at(at).z + 0.5 });
        one.addEffect('slowness', 20000, { amplifier: 255, showParticles: false });
        return [`${kind} ${i}`, one];
      });
    },
    698: (c) => c.mobs.forEach(([, e]) => e.isValid && e.remove()),
  }, (c) => {
    if (!c.mobs) return void (hurts.length = 0);
    for (const [id, blow] of hurts.splice(0)) c.note('hurt', [c.mobs.find(([, e]) => e.isValid && e.id === id)?.[0] ?? 'another', ...blow]);
    c.mobs.forEach(([name, e]) => c.change(name, e.isValid ? Math.round(e.getComponent('minecraft:health').currentValue * 100) / 100 : 'dead'));
  });
