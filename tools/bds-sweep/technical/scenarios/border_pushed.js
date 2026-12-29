// B14, after `border_walls`: does a border block's column hold what is pushed? A survival member, a creative operator and a cow
// stand against it, at its height and 3 above it, and a piston, a sticky piston with slime or the lid of a shulker box pushes
// them along x, five times each; and the same where the row is empty.
import { ItemStack } from '@minecraft/server';

const SUBJECTS = [['survival member', 'BDSSweep', 'Placer2'], ['creative operator', 'Placer1', 'Placer3'], ['cow', undefined, 'Placer4']];
const PLAYERS = ['BDSSweep', 'Placer1', 'Placer2', 'Placer3', 'Placer4'];
export const options = { players: PLAYERS, stand: PLAYERS.map((_, i) => [30.5 + i, -60, 40.5]), settle: 40 };
export const scenarios = {};
const ROWS = ['border_block', 'air'];
const HEIGHTS = { 'its height': 0, '3 above': 3 };
const PUSHERS = ['piston', 'sticky piston with slime', 'shulker lid'];
const AT = 6;
const TRIAL = 44;
const PUSH = 18;
const PLAYS = ROWS.flatMap((row, r) => Object.entries(HEIGHTS).flatMap(([height, y]) => PUSHERS.flatMap((pusher) => [...Array(5)].map((_, n) => ({ row, r, height, y, pusher, n })))));
const round = (n) => Math.round(n * 1e3) / 1e3;
const spot = (c, x, y, z) => ({ x: c.origin.x + x, y: c.origin.y + y, z: c.origin.z + z });
// Obsidian: slime does not stick to it.
const tower = (c, row, dz) => {
  c.fill([-1, -1, dz - 1], [14, 6, dz + 3], 'obsidian');
  for (const [low, high] of [[0, 1], [3, 5]]) c.fill([0, low, dz], [13, high, dz + 2], 'air');
  for (const z of [0, 1, 2]) c.set([AT, 0, dz + z], row);
};
SUBJECTS.forEach(([subject, name, opener], i) => {
  scenarios[subject] = {
    origin: [8 + 20 * i, -40, 8],
    ticks: PLAYS.length * TRIAL,
    build(c) {
      ROWS.forEach((row, r) => tower(c, row, r * 8));
      if (i === 1) c.ask('console', `op ${name}`);
      if (name) c.run(`gamemode ${i === 1 ? 'creative' : 'survival'} ${name}`);
      c.run(`gamemode survival ${opener}`);
      c.order(opener, 'select 0');
    },
    each(c, t) {
      const play = PLAYS[Math.floor(t / TRIAL)];
      if (!play) return;
      const { row, r, height, y, pusher, n } = play;
      const at = t % TRIAL;
      const z = r * 8;
      const key = `${row}, ${height}, ${pusher} ${n}`;
      const clear = () => c.fill([0, y, z], [AT - 1, y + 1, z + 2], 'air');
      if (at === 0) {
        clear();
        if (name) {
          const start = spot(c, 5.65, y, z + 1.5);
          c.run(`tp ${name} ${start.x} ${start.y} ${start.z} -90 0`);
          c.order(name, 'look -90 0');
        }
        const by = spot(c, 4.5, y, z + 0.5);
        if (pusher === 'shulker lid') {
          c.set([3, y, z + 1], 'obsidian');
          c.run(`tp ${opener} ${by.x} ${by.y} ${by.z} 26 45`);
          c.order(opener, 'look 26 45');
          const box = c.player(opener).getComponent('minecraft:inventory').container;
          box.clearAll();
          box.setItem(0, new ItemStack('minecraft:undyed_shulker_box', 1));
        } else if (n === 0) {
          const away = spot(c, 11.5, y, z + 0.5);
          c.run(`tp ${opener} ${away.x} ${away.y} ${away.z} 90 0`);
        }
      }
      if (at === 6) {
        if (pusher === 'piston') c.set([4, y, z + 1], 'piston', { facing_direction: 4 });
        else if (pusher !== 'shulker lid') c.set([3, y, z + 1], 'sticky_piston', { facing_direction: 4 }).set([4, y, z + 1], 'slime');
        // The clicked side gives a box its direction, and no command does.
        else c.order(opener, `use-on ${c.text([3, y, z + 1])} 5`);
      }
      if (at === 8 && !name) {
        c.one = c.dimension.spawnEntity('minecraft:cow', spot(c, 5.5, y, z + 1.5));
        c.one.addEffect('slowness', 20000, { amplifier: 255, showParticles: false });
      }
      if (at === PUSH) {
        if (pusher === 'piston') c.set([3, y, z + 1], 'redstone_block');
        else if (pusher !== 'shulker lid') c.set([2, y, z + 1], 'redstone_block');
        else c.order(opener, `use-on ${c.text([4, y, z + 1])} 2`);
      }
      const one = name ? c.player(name) : c.one;
      if (at >= 12 && one?.isValid) {
        const { x, y: up, z: side } = one.location;
        c.change(key, [round(x - c.origin.x), round(up - c.origin.y), round(side - c.origin.z - z)]);
      }
      if (at === PUSH + 12) c.note(`${key} pusher`, [2, 3, 4, 5].map((x) => c.describe([x, y, z + 1]).split('[')[0]).join(' '));
      if (at === TRIAL - 1) {
        clear();
        if (!name && c.one?.isValid) c.one.remove();
      }
    },
  };
});
