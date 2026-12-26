// T2, C17: how long may a stasis chamber be left alone? Six chambers far from one another, a pearl of its own player in each. The
// players leave, 700 or 5,000 blocks away; after a while a scout comes and shuts the lid. At one chamber somebody stays the whole
// time. Or the chamber stands on land that is kept loaded for a spawn point: its thrower's, or another player's. The console is asked where the pearls are meanwhile, for a script does not see what does not tick.
import { world } from '@minecraft/server';
import { shared } from './shared.js';

const { players, cases } = shared;
const [SCOUT, KEEPER] = players.slice(-2);
const TOP = -20;
const X = (i) => 2000 + 1000 * i;
export const options = { players, stand: players.map((_, i) => (i < cases.length ? [X(i) + 4.5, -60, 2000.5] : [-3000, -60, -3000])), settle: 100, areas: [], live: true, rules: ['sendcommandfeedback true'] };
const round = (n) => Math.round(n * 100) / 100;
const at = (i, y, dx = 0) => `${X(i) + dx} ${y} 2000`;
const THROW = 100;
const hits = [];
world.afterEvents.projectileHitBlock.subscribe(({ location, source }) => hits.push([source?.name ?? 'nobody', ...['x', 'y', 'z'].map((axis) => round(location[axis]))]));
const pearl = (c, i) => c.dimension.getEntities({ type: 'minecraft:ender_pearl' }).find((e) => Math.abs(e.location.x - X(i)) < 20);
const pose = (who) => {
  const { x, y, z } = world.getAllPlayers().find((one) => one.name === who).location;
  return [x, y, z];
};
export const scenarios = {
  alone: {
    origin: [-3000, -60, -3000],
    unloaded: true,
    ticks: 2800,
    build() {},
    each(c, t) {
      if (t === 0) cases.forEach((_, i) => {
        c.run(`fill ${X(i) - 1} -60 1999 ${X(i) + 1} ${TOP} 2001 glass`);
        c.run(`fill ${at(i, -60)} ${at(i, TOP)} water`);
        c.run(`setblock ${at(i, TOP + 1)} trapdoor ["open_bit"=true]`);
      });
      if (t === 0) {
        c.run('spawnpoint @a -3000 -60 -3000');
        cases.forEach(({ point, whose }, i) => point !== undefined && c.run(`spawnpoint ${whose === 'another' ? KEEPER : players[i]} ${X(i) + 16 * point} -60 2000`));
      }
      if (t === 5) cases.forEach((_, i) => c.run(`setblock ${at(i, -60)} soul_sand`));
      if (t === THROW - 20) cases.forEach((_, i) => {
        c.player(players[i]).getComponent('minecraft:inventory').container.setItem(0, c.item('ender_pearl', 16));
        c.order(players[i], 'select 0');
        c.order(players[i], 'look 0 90');
      });
      if (t === THROW - 4) cases.forEach((_, i) => c.run(`tp ${players[i]} ${X(i) + 0.5} ${TOP + 7} 2000.5 0 90`));
      if (t === THROW) cases.forEach((_, i) => c.run(`tellraw ${players[i]} {"rawtext":[{"text":"bds-sweep:use"}]}`));
      // From rest, in the middle: a thrown one drifts to the glass.
      if (t === THROW + 4) cases.forEach((_, i) => {
        const one = pearl(c, i);
        one?.teleport({ x: X(i) + 0.5, y: TOP + 4, z: 2000.5 });
        one?.clearVelocity();
      });
      if (t === THROW + 15) cases.forEach((_, i) => c.run(`tp ${players[i]} ${X(i) + 6.5} -60 2000.5`));
      cases.forEach(({ goes, away, leaves }, i) => {
        if (goes === 'quit' && t === leaves + 200) c.order(players[i], 'quit');
        if (goes === 'quit' && t === leaves + 700) c.ask('join', players[i], i);
        if (goes === 'nether' && t === leaves + 200) (c.run(`gamemode creative ${players[i]}`), c.run(`execute in nether run tp ${players[i]} 300 120 300`));
        if (goes === 'nether' && t === leaves + 700) c.run(`execute in overworld run tp ${players[i]} ${X(i) + 6.5} -60 ${2000 + away}`);
      });
      cases.forEach(({ name, away, leaves, comes, kept }, i) => {
        if (kept && t === leaves - 100) c.run(`tp ${KEEPER} ${X(i) - 6} -60 2000`);
        if (t === leaves) {
          c.note(`${name}: left`, pearl(c, i) ? round(pearl(c, i).location.y - TOP) : 'no pearl');
          c.run(`tp ${players[i]} ${X(i) + 6.5} -60 ${2000 + away}`);
        }
        if (!kept && t === comes) c.run(`tp ${SCOUT} ${X(i) + 6} -60 2006`);
        // From the tick its chunk ticks again.
        if (t > comes && !c[`seen${i}`] && pearl(c, i)) {
          c[`seen${i}`] = true;
          c.note(`${name}: seen again`, [t - comes, round(pearl(c, i).location.y - TOP)]);
        }
        if (t === comes + 50) {
          c.note(`${name}: before`, [...pose(players[i]).map(round), pearl(c, i) ? round(pearl(c, i).location.y - TOP) : 'no pearl']);
          c.run(`setblock ${at(i, TOP + 1)} trapdoor ["open_bit"=false]`);
        }
        if (t === comes + 105) {
          const [x, y, z] = pose(players[i]);
          c.note(`${name}: after`, [Math.hypot(x - X(i), z - 2000) < 5 ? 'PULLED' : 'not pulled', round(x - X(i)), round(y - TOP), round(z - 2000), pearl(c, i) ? 'the pearl is there' : 'gone']);
        }
      });
      for (const hit of hits.splice(0)) c.note('hit', hit);
      for (const when of [700, 950, 1050, 1600, 2000]) if (t === when || t === when + 5) c.ask('console', 'querytarget @e[type=ender_pearl]');
    },
    over: (c) => c.t > Math.max(...cases.map(({ comes }) => comes)) + 110,
  },
};
