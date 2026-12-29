// B5: bone meal. Eight survival players click a fresh plant each with one bone meal, again and again; what the click made of
// the plant, what it grew around it and whether the meal is gone is counted by plant.
import { aim, click, give, options as eight, shifts, sweep, taken } from './clicks.js';
import { shared } from './shared.js';

export const options = { ...eight, rules: ['dotiledrops false', 'randomtickspeed 0'] };
const { plants, tries } = shared;
const LENGTH = 8;
const AT = [0, 0, 3];
const LOW = [-5, -1, 0];
const HIGH = [5, 13, 9];
const cells = [];
for (let x = LOW[0]; x <= HIGH[0]; x++) for (let y = LOW[1]; y <= HIGH[1]; y++) for (let z = LOW[2]; z <= HIGH[2]; z++) cells.push([x, y, z]);
const total = {};
const count = (into, key, n = 1) => (into[key] = (into[key] ?? 0) + n);
const set = (c, at, block) => c.run(`setblock ${c.text(at)} ${block}`, false);
const jobs = plants.flatMap((plant) => Array.from({ length: tries }, () => plant));
let left = 8;
const scenes = shifts('bonemeal', jobs, LENGTH, (c) => c.fill([-7, -1, -3], [7, -1, 11], 'stone'), (c, plant, k, player) => {
  if (k === 0) {
    sweep(c);
    for (const _ of [1, 2]) c.fill([LOW[0] - 1, 0, LOW[2]], [HIGH[0] + 1, HIGH[1], HIGH[2] + 1], 'air');
    c.fill([LOW[0], -1, LOW[2] + 1], [HIGH[0], -1, HIGH[2]], plant.floor);
    for (const [[x, y, z], block] of plant.blocks) set(c, [AT[0] + x, AT[1] + y, AT[2] + z], block);
    give(c, player, 'minecraft:bone_meal', 2);
    aim(c, player, { yaw: 0, pitch: 25 });
  }
  if (k === 3) {
    c.before = cells.map((at) => c.describe(at));
    click(c, player, { on: AT.map((v, i) => v + (plant.click?.[i] ?? 0)), face: plant.face ?? 1 });
  }
  if (k !== LENGTH - 1) return;
  const s = (total[plant.name] ??= { tries: 0, used: 0, changed: 0, plant: {}, around: {}, cells: {} });
  s.tries++;
  if (taken(c, player)) s.used++;
  const kinds = {};
  let n = 0;
  cells.forEach((at, i) => {
    const now = c.describe(at);
    if (now === c.before[i]) return;
    n++;
    if (at[0] === AT[0] && at[1] === AT[1] && at[2] === AT[2]) count(s.plant, now);
    // Trees and patches by their blocks, what is small with its states.
    else count(kinds, plant.big ? now.split('[')[0] : `${at.map((v, axis) => v - AT[axis]).join(' ')} ${now}`);
  });
  if (n) s.changed++;
  count(s.cells, n);
  for (const [kind, m] of Object.entries(kinds)) {
    const sum = (s.around[kind] ??= [0, 0]);
    sum[0]++;
    sum[1] += m;
  }
});
for (const scenario of Object.values(scenes)) {
  const { each, ticks } = scenario;
  scenario.each = (c, t) => {
    each(c, t);
    // The last player to finish says it all.
    if (t === ticks - 1 && --left === 0) for (const [name, s] of Object.entries(total)) c.note(name, s);
  };
}
export const scenarios = scenes;
