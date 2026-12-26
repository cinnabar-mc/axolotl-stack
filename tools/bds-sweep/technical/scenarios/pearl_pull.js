// T2, C17: when does a pearl in a stasis chamber pull its thrower? Pools 3 wide side by side; each thrower is somewhere else when the
// lids shut, 70 ticks after the throw. In some pools the pearl is touched by the script, to see whether that alone changes it.
import { world } from '@minecraft/server';
import { shared } from './shared.js';

const { players, cases } = shared;
export const options = { players, stand: players.map(() => [8.5, -60, 24.5]), settle: 60, live: true };
const TOP = -20;
const round = (n) => Math.round(n * 100) / 100;
const at = (i, y, dx = 0, dz = 0) => `${8 + 16 * i + dx} ${y} ${8 + dz}`;
const lid = (c, i, open) => c.run(`fill ${at(i, TOP + 1, -1, -1)} ${at(i, TOP + 1, 1, 1)} trapdoor ["open_bit"=${open}]`, false);
const THROW = 100;
const SHUT = THROW + 70;
const hits = [];
world.afterEvents.projectileHitBlock.subscribe(({ projectile, location, source }) => hits.push([projectile.typeId.slice(10), source?.name ?? 'nobody', ...['x', 'y', 'z'].map((axis) => round(location[axis]))]));
export const scenarios = {
  pull: {
    origin: [0, -60, 0],
    ticks: SHUT + 160,
    build(c) {
      cases.forEach((_, i) => {
        c.run(`fill ${at(i, -60, -2, -2)} ${at(i, TOP, 2, 2)} glass`);
        c.run(`fill ${at(i, -60, -1, -1)} ${at(i, TOP, 1, 1)} water`);
        lid(c, i, true);
      });
      c.run('gamemode survival @a');
    },
    each(c, t) {
      const pearl = (i) => c.dimension.getEntities({ type: 'minecraft:ender_pearl' }).find((e) => Math.abs(e.location.x - 8.5 - 16 * i) < 4);
      if (t === 5) cases.forEach((_, i) => c.run(`fill ${at(i, -60, -1, -1)} ${at(i, -60, 1, 1)} soul_sand`));
      if (t === THROW - 20) cases.forEach((_, i) => {
        c.player(players[i]).getComponent('minecraft:inventory').container.setItem(0, c.item('ender_pearl', 16));
        c.order(players[i], 'select 0');
        c.order(players[i], 'look 0 90');
      });
      if (t === THROW - 4) cases.forEach((_, i) => c.run(`tp ${players[i]} ${8.5 + 16 * i} ${TOP + 7} 8.5 0 90`));
      if (t === THROW) for (const who of players) c.run(`tellraw ${who} {"rawtext":[{"text":"bds-sweep:use"}]}`);
      if (t === THROW + 5) cases.forEach(({ touch }, i) => {
        const one = pearl(i);
        c.note(`${i} pearl`, one ? round(one.location.y - TOP) : 'none');
        if (touch === 'moved') one?.teleport({ x: 8.5 + 16 * i, y: TOP + 4, z: 8.5 });
        if (touch) one?.clearVelocity();
      });
      if (t === THROW + 12) cases.forEach(({ away }, i) => c.run(`tp ${players[i]} ${24.5 + away} -60 ${24.5 + i}`));
      if (t === SHUT) cases.forEach((one, i) => {
        c.note(`${one.name}: before`, [round(c.player(players[i]).location.x), pearl(i) ? round(pearl(i).location.y - TOP) : 'no pearl']);
        lid(c, i, false);
      });
      for (const hit of hits.splice(0)) c.note('hit', [t - SHUT, ...hit]);
      if (t > SHUT) cases.forEach((one, i) => {
        const { x, y, z } = c.player(players[i]).location;
        const health = c.player(players[i]).getComponent('minecraft:health').currentValue;
        const now = JSON.stringify([Math.round(x), health]);
        one.last ??= now;
        if (now !== one.last) c.note(`${one.name}: moves`, [t - SHUT, round(x - 8 - 16 * i), round(y - TOP), round(z - 8), health]);
        one.last = now;
      });
      if (t === SHUT + 150) cases.forEach((one, i) => c.note(`${one.name}: after`, [round(c.player(players[i]).location.x), pearl(i) ? 'the pearl is there' : 'gone']));
    },
  },
};
