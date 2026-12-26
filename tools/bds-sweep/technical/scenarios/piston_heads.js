// An extended piston loses its head, or its base. Both kinds, facing east, with a stone in front: base at 0, head at 1, the stone at 2.
// Power comes at 10. The blow falls at 30 on what stands still, or in one of the six ticks after the power came or went (at 30): the move is the fourth and the fifth. Power goes at 50 and comes again at 80.
// Something may be put where the head was, at 34. `MODE=player`: a scripted player breaks it, one cell after the other.
import { shared } from './shared.js';

const PLAYER = shared.mode === 'player', P = 'BDSSweep';
export const options = PLAYER
  ? { players: [P], stand: [[8.5, -60, 12.5, 180, 40]], spacing: 8, columns: 4, settle: 20, first: [8, 8], areas: [], rules: ['dofiretick false', 'domobspawning false'] }
  : { spacing: 8, columns: 24, settle: 30, first: [8, 8], rules: ['dofiretick false'] };
export const scenarios = {};
const attempt = (f) => { try { return f(); } catch { return undefined; } };
const BLOCKS = { base: [0, 0, 0], head: [1, 0, 0], front: [2, 0, 0], beyond: [3, 0, 0] };
const power = (on) => (c) => c.run(`setblock ${c.text([-1, 0, 0])} ${on ? 'redstone_block' : 'air'}`, false);
const HOW = {
  'setblock air': (at) => (c) => c.run(`setblock ${c.text(at)} air`, false),
  'setblock air destroy': (at) => (c) => c.run(`setblock ${c.text(at)} air destroy`, false),
  // Small enough to break what it stands over and to leave the stone: a power of 1, just above.
  'an explosion': (at) => (c) => c.dimension.createExplosion(c.at([at[0] + (at[0] ? 0.8 : 0.2), 1.15, 0.5]), 1, { breaksBlocks: true }),
};
const PUT = {
  'a torch': (c) => c.run(`setblock ${c.text(BLOCKS.head)} torch ["torch_facing_direction"="top"]`),
  'a frame on the floor': (c) => c.run(`setblock ${c.text(BLOCKS.head)} frame ["facing_direction"=1]`),
  'a stone': (c) => c.run(`setblock ${c.text(BLOCKS.head)} stone`),
  'a chest with emeralds': (c) => (c.run(`setblock ${c.text(BLOCKS.head)} chest`), c.put(BLOCKS.head, 0, 'emerald', 7)),
  water: (c) => c.run(`setblock ${c.text(BLOCKS.head)} water`),
};
// `acts`: [tick, what is done] beside the power.
const cell = (name, kind, acts, from = 0, off = 50, on = 80, ticks = 115) => {
  scenarios[`${kind}, ${name}`] = {
    ticks: from + ticks,
    watch: from,
    blocks: BLOCKS,
    containers: name.includes('chest') ? { 'the chest': BLOCKS.head } : {},
    entities: [[-2, 0, -3], [6, 3, 3]],
    build: (c) => (c.run(`setblock ${c.text(BLOCKS.base)} ${kind} ["facing_direction"=4]`), c.set(BLOCKS.head, 'stone')),
    at: Object.fromEntries(
      [[10, power(true)], [off, power(false)], [on, power(true)], ...acts].reduce((all, [t, act]) => {
        const old = all.get(from + t);
        return all.set(from + t, old ? (c) => (old(c), act(c)) : act);
      }, new Map()),
    ),
    each(c, t) {
      if (t < from) return;
      // What lies near is picked up: it is counted there.
      if (PLAYER && t < from + ticks) c.change('the player carries', c.carried(P));
      const piston = attempt(() => c.block(BLOCKS.base).getComponent('minecraft:piston'));
      c.change('the piston is', piston ? [attempt(() => piston.state) ?? 'unknown', attempt(() => piston.isMoving) ? 'moving' : 'still', attempt(() => piston.getAttachedBlocksLocations().map((b) => b.x - c.origin.x)) ?? []] : 'none');
    },
  };
};
const KINDS = ['piston', 'sticky_piston'];
const PARTS = { head: BLOCKS.head, base: BLOCKS.base };
if (PLAYER) {
  let n = 0;
  for (const kind of KINDS)
    for (const [part, at] of Object.entries(PARTS))
      for (const mode of ['survival', 'creative']) {
        cell(`the ${part} broken by a player in ${mode}`, kind, [
          [0, (c) => {
            c.run(`gamemode ${mode} ${P}`);
            c.run(`clear ${P}`, false);
            c.run(`replaceitem entity ${P} slot.hotbar 0 diamond_pickaxe`);
            c.order(P, 'select 0');
            c.run(`tp ${P} ${c.text([at[0] + 0.5, 0, 2.5])} 180 40`);
          }],
          // From the south side. In survival it is dug for a second, which is longer than a pickaxe needs.
          [30, (c) => c.order(P, `mine ${c.text(at)} 3 ${mode === 'survival' ? 20 : 0}`)],
        ], n++ * 160, 70, 110, 150);
      }
} else
  for (const kind of KINDS) {
    for (const [how, by] of Object.entries(HOW)) for (const [part, at] of Object.entries(PARTS)) cell(`the ${part} broken by ${how}`, kind, [[30, by(at)]]);
    for (const [what, put] of Object.entries(PUT)) cell(`the head gone by setblock air, then ${what} there`, kind, [[30, HOW['setblock air'](BLOCKS.head)], [34, put]]);
    // A head broken in the first tick of the way out leaves the piston extended without one (below): what of a thing in its place, and of a block set beside it?
    for (const [what, put] of Object.entries({ ...PUT, 'a stone beside the base': (c) => c.run(`setblock ${c.text([0, 0, 1])} stone`), 'a stone beside the head': (c) => c.run(`setblock ${c.text([1, 0, 1])} stone`) }))
      cell(`the head gone as it came out, then ${what}`, kind, [[14, HOW['setblock air'](BLOCKS.head)], [24, put]]);
    for (const [part, at] of Object.entries(PARTS))
      for (const how of ['setblock air', 'setblock air destroy'])
        for (const wait of [0, 1, 2, 3, 4, 5, 6]) {
          cell(`the ${part} broken by ${how} ${wait} ticks after the power came`, kind, [[10 + wait, HOW[how](at)]]);
          cell(`the ${part} broken by ${how} ${wait} ticks after the power went`, kind, [[30 + wait, HOW[how](at)]], 0, 30);
        }
  }
