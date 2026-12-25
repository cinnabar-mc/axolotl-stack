// B2: block items that care for what is around: each trial builds its few blocks, a survival player clicks one of them,
// and every block that changed near it is read four ticks later. The trials come from situations.py.
import { BlockPermutation } from '@minecraft/server';
import { actors, aim, beside, click, give, options as shared4, shifts, sweep, taken } from './clicks.js';
import { shared } from './shared.js';

export const options = { ...shared4, time: shared.time ?? 'noon' };
const LENGTH = 7;
const LOW = [-3, 0, 0];
const HIGH = [3, 4, 6];
// Water and lava on their way are no answer.
const FLOWS = /^(air|(flowing_)?(water|lava))\b/;
const cells = [];
for (let x = LOW[0]; x <= HIGH[0]; x++) for (let y = -1; y <= HIGH[1]; y++) for (let z = LOW[2]; z <= HIGH[2]; z++) cells.push([x, y, z]);
// A chest says by its slots whether it is a pair.
const look = (c) => cells.map((at) => {
  const text = c.describe(at);
  return /^[a-z_]*chest\[/.test(text) && !text.startsWith('ender') ? `${text} of ${c.container(at)?.size}` : text;
});
export const scenarios = shifts('situations', shared.trials, LENGTH, (c) => {
  // One dark hall over all the players.
  if (shared.dark) {
    const [x, z] = [-c.origin.x - 24, -c.origin.z - 24];
    const [east, south] = [x + 120, z + 90];
    for (const [from, to] of [[[x, 0, z], [east, 8, z]], [[x, 0, south], [east, 8, south]], [[x, 0, z], [x, 8, south]], [[east, 0, z], [east, 8, south]]]) c.fill(from, to, 'stone');
    for (let part = x; part <= east; part += 40) c.fill([part, 8, z], [Math.min(part + 39, east), 8, south], 'stone');
  }
  c.fill([-4, -1, -4], [4, -1, 7], 'stone');
}, (c, trial, k, player) => {
  if (k === 0) {
    // Water runs further than what is read, and air over a waterlogged block leaves its water: twice.
    for (const _ of [1, 2]) c.fill([-8, 0, -6], [8, HIGH[1], 9], 'air');
    c.fill([LOW[0], -1, LOW[2]], [HIGH[0], -1, HIGH[2]], 'stone');
    sweep(c);
    for (const [x, y, z, block] of trial.set) {
      try {
        c.dimension.runCommand(`setblock ${c.text([x, y, z])} ${block}`);
      } catch (error) {
        // /setblock does not know the name (concrete and wool double slabs): a script does.
        c.block([x, y, z]).setPermutation(BlockPermutation.resolve(`minecraft:${block}`));
      }
    }
    c.refused = give(c, player, `minecraft:${trial.item}`, trial.count);
    aim(c, player, trial);
    if (trial.sneak) c.order(player, 'sneak on');
  }
  if (k === 1) c.before = look(c);
  if (k === 2) click(c, player, trial);
  // An open screen would swallow the clicks after it.
  if (k === 5) c.order(player, 'close-inventory');
  if (k === 5 && trial.sneak) c.order(player, 'sneak off');
  if (k === LENGTH - 1) {
    const now = look(c);
    const seen = {};
    const close = [trial.on, beside(trial.on, trial.face)].map(String);
    cells.forEach((at, i) => {
      if (now[i] === c.before[i] || (FLOWS.test(now[i]) && FLOWS.test(c.before[i]) && !close.includes(String(at)))) return;
      seen[at.join(' ')] = now[i];
    });
    const used = taken(c, player);
    const others = actors(c).filter((e) => e.typeId !== 'minecraft:item').map((e) => e.typeId);
    if (others.length) seen.actors = others;
    // What did not come out as asked for is worth a look: `set` holds the blocks that BDS made of the trial's.
    c.note(trial.name, { ...(c.refused && { error: c.refused }), ...(used !== (Object.keys(seen).length ? 1 : 0) && { used }), ...seen });
  }
});
