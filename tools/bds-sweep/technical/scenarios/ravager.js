// For the raid lane: a ravager against a player who holds up a shield and one who does not, against one who turns the
// back, and the roar alone among cows, a pillager and a villager at growing distances. A second player watches; both
// clients record every packet (technical_wire.py ravager).
import { follow } from './actors.js';

const P = 'BDSSweep';
const W = 'BDSWatch';
export const options = { players: [P, W], stand: [[8.5, -60, 8.5], [8.5, -55, 0.5]], settle: 40, first: [8, 8], time: 'midnight', rules: ['naturalregeneration false'] };
export const scenarios = {};
const round = (n) => Math.round(n * 1e4) / 1e4;
let shift = 0;
const scene = (name, ticks, { shield, back, build, at = {}, each }) => {
  const start = shift;
  shift += ticks + 4;
  scenarios[name] = {
    origin: [8, -60, 8],
    shift: start,
    ticks,
    at: {
      0(c) {
        c.dimension.getEntities({ excludeTypes: ['minecraft:player'] }).forEach((e) => e.remove());
        c.mark(name);
        c.run(`tp ${W} ${c.text([0, 6, -9])}`);
        c.run(`tp ${P} ${c.text([0, 0, 0])}`);
        c.run(`gamemode creative ${W}`, false);
        c.run(`gamemode survival ${P}`, false);
        c.run(`effect ${P} health_boost infinite 100 true`);
        c.run(`effect ${P} instant_health 1 20 true`);
        c.run(`replaceitem entity ${P} slot.weapon.offhand 0 ${shield ? 'shield' : 'air'}`, false);
        c.order(P, `sneak ${shield ? 'on' : 'off'}`);
        c.order(P, 'look 0 0');
        build?.(c);
      },
      ...at,
    },
    each(c, t) {
      if (each) each(c, t);
      const who = c.player(P);
      if (c.one?.isValid) {
        follow(c, 'ravager', c.one);
        c.change('turned', round(c.one.getRotation().y));
        // The player keeps its face, or its back, to it.
        if (t % 4 === 0 && !each) {
          const [dx, dz] = [c.one.location.x - who.location.x, c.one.location.z - who.location.z];
          c.order(P, `look ${Math.round((Math.atan2(-dx, dz) * 180) / Math.PI) + (back ? 180 : 0)} 0`);
        }
      }
      follow(c, 'player', who);
      if (shield) c.change('shield worn', who.getComponent('minecraft:equippable').getEquipment('Offhand')?.getComponent('minecraft:durability').damage ?? 'gone');
      const v = who.getVelocity();
      c.change('player speed', [v.x, v.y, v.z].map(round));
    },
  };
};
const come = (c) => (c.one = c.dimension.spawnEntity('minecraft:ravager', c.at([0.5, 0, 7.5])));
scene('no shield', 300, { at: { 20: come } });
scene('shield up', 900, { shield: true, at: { 20: come } });
scene('shield up, back turned', 300, { shield: true, back: true, at: { 20: come } });
// The event the shield's block fires, without anybody near who is hit: what the stun and the roar take, and whom it throws.
const RING = [['cow', 1.6, 0], ['cow', 3, 1], ['cow', 4, 2], ['cow', 5, 3], ['cow', 6, 4], ['pillager', 3, 5], ['villager_v2', 3, 6], ['zombie', 3, 7], ['armor_stand', 2.5, 8]];
scene('stunned among others', 200, {
  build: (c) => c.run(`tp ${P} ${c.text([0, 0, -4])}`),
  at: {
    20(c) {
      c.one = c.dimension.spawnEntity('minecraft:ravager', c.at([0.5, 0, 0.5]));
      c.ring = RING.map(([kind, far, n]) => {
        const turn = (n * 2 * Math.PI) / RING.length;
        const one = c.dimension.spawnEntity(`minecraft:${kind}`, c.at([0.5 + far * Math.sin(turn), 0, 0.5 + far * Math.cos(turn)]));
        if (kind !== 'armor_stand') one.addEffect('slowness', 20000, { amplifier: 255, showParticles: false });
        return [`${kind} at ${far}`, one];
      });
    },
    24: (c) => (c.one.triggerEvent('minecraft:become_stunned'), c.note('event', 'become_stunned')),
  },
  each: (c, t) => t > 20 && c.ring.forEach(([name, one]) => follow(c, name, one)),
});
// How far the roar reaches: cows on the axes and on the diagonals, their middles so far from its own.
for (const [name, spots] of [['near', [[4.5, 0], [-5, 0], [0, 5.5], [0, -6]]], ['far', [[6.5, 0], [-7, 0], [0, 7.5], [0, -8]]], ['diagonal', [[4, 4], [-4.5, 4.5], [-5, -5], [5.5, -5.5]]], ['up', [[2, 0, 3], [-2, 0, 4], [0, 2, 5], [0, -2, 6]]]])
  scene(`a roar, cows ${name}`, 100, {
    build: (c) => c.run(`tp ${P} ${c.text([0, 0, -20])}`),
    at: {
      20(c) {
        c.one = c.dimension.spawnEntity('minecraft:ravager', c.at([0.5, 0, 0.5]));
        c.ring = spots.map(([x, z, y = 0]) => {
          if (y) c.set([x, y - 1, z], 'stone');
          const one = c.dimension.spawnEntity('minecraft:cow', c.at([x + 0.5, y, z + 0.5]));
          one.addEffect('slowness', 20000, { amplifier: 255, showParticles: false });
          return [`cow at ${[x, y, z].join(' ')}`, one];
        });
      },
      24: (c) => c.one.triggerEvent('minecraft:start_roar'),
      98: (c) => spots.forEach(([x, z, y]) => y && c.set([x, y - 1, z], 'air')),
    },
    each: (c, t) => t > 20 && c.ring.forEach(([who, one]) => follow(c, who, one)),
  });
scene('stunned, without mob griefing', 200, {
  build: (c) => (c.run('gamerule mobgriefing false'), c.run(`tp ${P} ${c.text([0, 0, -2])}`)),
  at: {
    20: (c) => (c.one = c.dimension.spawnEntity('minecraft:ravager', c.at([0.5, 0, 0.5]))),
    24: (c) => c.one.triggerEvent('minecraft:become_stunned'),
    198: (c) => c.run('gamerule mobgriefing true'),
  },
  each: () => {},
});
