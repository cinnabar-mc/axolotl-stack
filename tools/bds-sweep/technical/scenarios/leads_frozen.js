// T2, B10: a sticky piston in a chunk that ticks pulls a row of slime that reaches into the next chunk, which is loaded and does
// not tick; a stone on its far end pushes an actor that stands on the row over the border. Then the row goes from under it:
// what ticks falls. Does it, and when: at once, when any actor is made here or in another dimension, when it is moved, when its old chunk ticks?
import { world } from '@minecraft/server';

const KINDS = ['armor_stand', 'cow', 'boat', 'minecart', 'item'];
export const options = { settle: 20, areas: [[0, 0, 31, 47]] };
const round = (n) => Math.round(n * 1e3) / 1e3;
const where = (one) => {
  try {
    return [round(one.location.x), round(one.location.y + 60), round(one.location.z)];
  } catch (error) {
    return 'not reached';
  }
};
const PULL = 60;
// What happens to the world, one after the other; a case for each, so that none answers for the other.
const EVENTS = {
  'nothing': () => {},
  'an actor is made here': (c) => c.dimension.spawnEntity('minecraft:armor_stand', { x: 4.5, y: -60, z: 44.5 }),
  'an actor is made in the Nether': () => world.getDimension('nether').spawnEntity('minecraft:armor_stand', { x: 8.5, y: 100, z: 8.5 }),
  'it is teleported where it is': (c) => c.pulled.forEach(({ one }) => {
    try {
      one?.teleport({ x: one.location.x, y: one.location.y, z: one.location.z });
    } catch (error) {
      c.note('teleport', `${error}`.slice(0, 80));
    }
  }),
  'its old chunk ticks': (c) => c.run('tickingarea add 16 0 0 31 0 47 rest true'),
};
const LONG = 260;
const names = Object.keys(EVENTS);
export const scenarios = {
  frozen: {
    origin: [0, -60, 0],
    ticks: (names.length + 1) * LONG,
    build: (c) => world.getDimension('nether').runCommand('tickingarea add 0 0 0 15 0 15 nether true'),
    each(c, t) {
      const n = Math.floor(t / LONG);
      const k = t % LONG;
      // The last round is the control: both chunks tick.
      const name = names[n] ?? 'both chunks tick';
      if (k === 0) {
        for (const area of ['tech0', 'near', 'rest']) c.run(`tickingarea remove ${area}`, false);
        c.run('tickingarea add 0 0 0 31 0 47 whole true');
      }
      if (k === 20) {
        for (const e of c.dimension.getEntities()) e.remove();
        c.fill([10, 0, 0], [20, 3, 47], 'air').fill([10, -1, 0], [20, -1, 47], 'obsidian');
        c.pulled = KINDS.map((kind, i) => {
          const z = 4 + 8 * i;
          c.set([12, 0, z], 'sticky_piston', { facing_direction: 4 }).set([11, 0, z], 'redstone_block');
          return { kind, z };
        });
      }
      if (k === 30) c.pulled.forEach((row) => {
        // The head is out by now.
        for (const x of [14, 15, 16, 17]) c.set([x, 0, row.z], 'slime');
        c.set([17, 1, row.z], 'stone');
        const at = { x: 16.3, y: -59, z: row.z + 0.5 };
        row.one = row.kind === 'item' ? c.dimension.spawnItem(c.item('stone', 1), at) : c.dimension.spawnEntity(`minecraft:${row.kind}`, at);
        row.one.clearVelocity();
      });
      if (k === 45 && n < names.length) {
        c.run('tickingarea remove whole');
        c.run('tickingarea add 0 0 0 15 0 47 near true');
      }
      if (k === 58) c.pulled.forEach(({ kind, one }) => c.note(`${name}: ${kind}`, ['before', where(one)]));
      if (k === PULL) c.pulled.forEach(({ z }) => c.set([11, 0, z], 'air'));
      if (k === PULL + 20) c.pulled.forEach(({ z }) => [13, 14, 15].forEach((x) => c.set([x, 0, z], 'air')));
      if (k === PULL + 90) EVENTS[name]?.(c);
      if (k >= PULL && c.pulled) c.pulled.forEach(({ kind, one }) => c.change(`${name}: ${kind}`, one.isValid ? where(one) : 'gone'));
      if (k === LONG - 1) c.run('tickingarea remove whole', false);
    },
  },
};
