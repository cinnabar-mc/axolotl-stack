// B5: how plants grow at a known rate of random ticks. A chunk holds plots of one plant; every plot is read every tick, and
// what it turned into is counted by what it was before. A plot that grew out of its cell is planted again at once, so that
// every tick of every plot counts. How often a chunk's blocks tick hangs on its highest sub-chunk, and a neighbour's tree may
// raise that: 64 lit redstone ores under the floor of each chunk, dark at their first random tick, tell its own rate.
import { shared } from './shared.js';

const { chunks, columns, ticks } = shared;
export const options = {
  settle: 60, time: shared.time, rules: [`randomtickspeed ${shared.speed}`, 'dotiledrops false', 'dofiretick false'],
  areas: [[0, 0, columns * 16 - 1, Math.ceil(chunks.length / columns) * 16 - 1]],
};
const TOP = 11;
const CONTROL = [];
for (let x = 0; x < 16; x += 2) for (let z = 1; z < 16; z += 2) CONTROL.push([x, -2, z]);
const plant = (c, plot) => {
  for (const [at, block] of c.kind.blocks) c.run(`setblock ${c.text([plot[0] + at[0], at[1], plot[1] + at[2]])} ${block}`, false);
};
// The states that say how far a plant is.
// A climber is told by its own state and by the cell it grows into: one that is as old as can be never grows.
const read = (c, plot) => (c.kind.base === undefined ? '' : `${c.describe([plot[0], c.kind.base, plot[1]]).replace(/ in water/, '')} + `) + c.describe([plot[0], c.kind.at ?? 0, plot[1]]);
const clear = (c, plot) => {
  const r = c.kind.room;
  const low = [Math.max(0, plot[0] - r), 0, Math.max(0, plot[1] - r)];
  const high = [Math.min(15, plot[0] + r), TOP, Math.min(15, plot[1] + r)];
  c.run(`fill ${c.text(low)} ${c.text(high)} ${c.kind.tank ? 'water' : 'air'}`, false);
};
const whole = (c) => {
  for (const at of CONTROL) c.set(at, 'lit_redstone_ore');
  c.dark = 0;
  c.fill([0, 0, 0], [15, TOP, 15], 'air').fill([0, -1, 0], [15, -1, 15], c.kind.floor);
  for (const at of c.kind.water ?? []) c.set(at, 'water');
  // Plants of the water stand in a tank, so that no other chunk is flooded.
  if (c.kind.tank) c.fill([0, 0, 0], [15, TOP, 15], 'glass').fill([1, 0, 1], [14, TOP, 14], 'water');
  for (const plot of c.kind.plots) plant(c, plot);
  c.was = c.kind.plots.map((plot) => read(c, plot));
};
export const scenarios = Object.fromEntries(chunks.map((kind, i) => [kind.name, {
  origin: [(i % columns) * 16, -60, Math.floor(i / columns) * 16],
  ticks,
  build(c) {
    c.kind = kind;
    c.stood = {};
    c.moved = {};
    whole(c);
  },
  each(c, t) {
    for (const at of CONTROL) {
      const ore = c.block(at);
      if (ore.typeId === 'minecraft:lit_redstone_ore') continue;
      c.dark++;
      ore.setType('minecraft:lit_redstone_ore');
    }
    let again = false;
    const replant = new Set();
    kind.plots.forEach((plot, n) => {
      const before = c.was[n];
      c.stood[before] = (c.stood[before] ?? 0) + 1;
      const now = read(c, plot);
      if (now === before) return;
      const what = `${before} > ${now}`;
      c.moved[what] = (c.moved[what] ?? 0) + 1;
      c.was[n] = now;
      const tip = (text) => text.split(' + ').at(-1).split('[')[0];
      const grown = tip(now) !== tip(before) || kind.ends?.some((end) => now.includes(end));
      if (!grown) return;
      // How high what grew is, before it goes.
      if (kind.room > 1) {
        let high = 0;
        for (let y = 1; y <= TOP; y++) if (c.describe([plot[0], y, plot[1]]).split('[')[0] !== 'air') high = y;
        const tall = `height ${high + 1}`;
        c.moved[tall] = (c.moved[tall] ?? 0) + 1;
      }
      clear(c, plot);
      replant.add(n);
      again = true;
    });
    if (again) {
      // A cleared box may have taken a neighbour with it.
      kind.plots.forEach((plot, n) => {
        if (c.describe([plot[0], 0, plot[1]]).split('[')[0] !== 'air' && c.was[n].split('[')[0] === kind.plant && !replant.has(n)) return;
        plant(c, plot);
        c.was[n] = read(c, plot);
      });
    }
    if (t === ticks - 1) c.note('counts', { control: [c.dark, CONTROL.length * ticks], stood: c.stood, moved: c.moved });
  },
}]));
