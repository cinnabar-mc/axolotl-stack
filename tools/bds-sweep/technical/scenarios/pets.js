// Cats and their sleeping owner (M13): three tamed cats, put 5, 14 and 18 blocks from the bed each evening as their owner lies down. In the first night
// the owner gets up after 60 ticks, in the others the night is skipped. Where the cats are, each tick of the first three nights, and what lies there in the
// morning, for 32 mornings. `night N` marks stand in the client's capture too, for the cats' flags.
import { bed } from './village.js';

const P = 'BDSSweep';
const LONG = 420;
const NIGHTS = 33;
const CATS = [['near', [5, 0, 1]], ['far', [0, 0, 14]], ['too far', [-18, 0, 0]]];
export const options = { players: [P], stand: [[8.5, -60, 10.5]], settle: 5, areas: [], time: '6000', rules: ['dodaylightcycle true', 'dotiledrops false'] };
const round = (n) => Math.round(n * 100) / 100;
export const scenarios = {
  'three cats': {
    origin: [8, -60, 8],
    ticks: LONG * NIGHTS,
    build(c) {
      bed(c, [0, 0, 0]);
      c.run(`gamemode survival ${P}`);
      for (const [, at] of CATS) c.summon('cat', at);
    },
    at: {
      10(c) {
        const all = c.entities([[-30, 0, -30], [30, 5, 30]]).filter((e) => e.typeId === 'minecraft:cat');
        c.cats = CATS.map(([name, [x, , z]]) => [name, all.find((e) => Math.hypot(e.location.x - c.origin.x - x, e.location.z - c.origin.z - z) < 4)]);
        for (const [name, cat] of c.cats) {
          if (!cat) return c.note('no cat', name);
          cat.nameTag = name;
          c.note(`${name}, tamed`, cat.getComponent('minecraft:tameable').tame(c.player(P)));
        }
      },
    },
    each(c, t) {
      if (t < 40 || !c.cats) return;
      const night = Math.floor((t - 40) / LONG);
      const at = (t - 40) % LONG;
      const me = c.player(P);
      if (at === 0) {
        c.run(`tp ${P} ${c.origin.x + 0.5} -60 ${c.origin.z + 1.7} 180 60`);
        c.run('time set 13000');
      }
      if (at === 15) {
        CATS.forEach(([, offset], n) => c.cats[n][1]?.isValid && c.cats[n][1].teleport(c.at(offset)));
        c.mark(`night ${night}`);
        c.order(P, `use-on ${c.text([0, 0, 0])} 1`);
      }
      if (at === 75 && night === 0) c.order(P, 'stop-sleeping');
      c.change('owner', me?.isSleeping ? 'asleep' : 'up');
      if (night < 3)
        for (const [name, cat] of c.cats) {
          if (!cat?.isValid) continue;
          const { x, y, z } = cat.location;
          c.change(name, [round(x - c.origin.x), round(y - c.origin.y), round(z - c.origin.z), Math.round(cat.getRotation().y)]);
        }
      else if (at === 100)
        for (const [name, cat] of c.cats) cat?.isValid && c.note(`${name}, asleep for a while`, [round(cat.location.x - c.origin.x), round(cat.location.y - c.origin.y), round(cat.location.z - c.origin.z)]);
      for (const item of c.entities([[-30, -1, -30], [30, 6, 30]]).filter((e) => e.typeId === 'minecraft:item')) {
        c.seen ??= new Set();
        if (c.seen.has(item.id)) continue;
        c.seen.add(item.id);
        const by = c.cats.filter(([, cat]) => cat?.isValid).sort(([, a], [, b]) => Math.hypot(a.location.x - item.location.x, a.location.z - item.location.z) - Math.hypot(b.location.x - item.location.x, b.location.z - item.location.z))[0];
        c.note('a present', [`night ${night}`, at, c.stackOf(item), round(item.location.x - c.origin.x), round(item.location.y - c.origin.y), round(item.location.z - c.origin.z), by?.[0]]);
      }
      if (at === LONG - 5) {
        c.run('kill @e[type=item]', false);
        c.run(`clear ${P}`, false);
      }
    },
  },
};
