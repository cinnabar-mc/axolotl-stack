// B2: block items that care for what is around: each trial builds its few blocks, a survival player clicks one of them,
// and every block that changed near it is read four ticks later. The trials come from situations.py.
import { actors, aim, click, give, options as shared4, shifts, sweep, taken } from './clicks.js';
import { shared } from './shared.js';

export const options = { ...shared4, time: shared.time ?? 'noon' };
const LENGTH = 7;
const LOW = [-3, 0, 1];
const HIGH = [3, 4, 6];
const cells = [];
for (let x = LOW[0]; x <= HIGH[0]; x++) for (let y = -1; y <= HIGH[1]; y++) for (let z = LOW[2]; z <= HIGH[2]; z++) cells.push([x, y, z]);
const look = (c) => cells.map((at) => c.describe(at));
export const scenarios = shifts('situations', shared.trials, LENGTH, (c) => {
  // One dark hall over the four players.
  if (shared.dark) {
    const [x, z] = [-c.origin.x - 24, -c.origin.z - 24];
    c.fill([x, 0, z], [x + 90, 8, z], 'stone');
    c.fill([x, 0, z + 90], [x + 90, 8, z + 90], 'stone');
    c.fill([x, 0, z], [x, 8, z + 90], 'stone');
    c.fill([x + 90, 0, z], [x + 90, 8, z + 90], 'stone');
    for (let part = 0; part <= 90; part += 30) c.fill([x + part, 8, z], [x + Math.min(part + 29, 90), 8, z + 90], 'stone');
  }
  c.fill([-4, -1, -4], [4, -1, 7], 'stone');
}, (c, trial, k, player) => {
  if (k === 0) {
    c.fill(LOW, HIGH, 'air');
    c.fill([LOW[0], -1, LOW[2]], [HIGH[0], -1, HIGH[2]], 'stone');
    sweep(c);
    for (const [x, y, z, block] of trial.set) c.run(`setblock ${c.text([x, y, z])} ${block}`, false);
    c.refused = give(c, player, `minecraft:${trial.item}`, trial.count);
    aim(c, player, trial);
  }
  if (k === 1) {
    if (trial.sneak) c.order(player, 'sneak on');
    c.before = look(c);
  }
  if (k === 2) click(c, player, trial);
  if (k === 5 && trial.sneak) c.order(player, 'sneak off');
  if (k === LENGTH - 1) {
    const now = look(c);
    const seen = {};
    cells.forEach((at, i) => now[i] !== c.before[i] && (seen[at.join(' ')] = now[i]));
    const used = taken(c, player);
    const others = actors(c).filter((e) => e.typeId !== 'minecraft:item').map((e) => e.typeId);
    if (others.length) seen.actors = others;
    // What did not come out as asked for is worth a look: `set` holds the blocks that BDS made of the trial's.
    c.note(trial.name, { ...(c.refused && { error: c.refused }), ...(used !== (Object.keys(seen).length ? 1 : 0) && { used }), ...seen });
  }
});
