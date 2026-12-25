// T2, C15: does a player's spawn point keep the chunks around it loaded, how many, and from when to when? The players stand far
// away from every place that is watched.
import { system, world } from '@minecraft/server';
import { plant, seen } from './loaded.js';
import { shared } from './shared.js';

const [A, B] = shared.players;
export const options = { players: shared.players, stand: [[-3000.5, -60, -3000.5], [-3000.5, -60, -3000.5]], settle: 5, areas: [], live: true };
const S1 = { name: 'one', x: 3200, z: 3200 };
const S2 = { name: 'two', x: 3200, z: -3200 };
const S3 = { name: 'world', x: -3200, z: 3200 };
// The control: around the players themselves chunks are loaded that do not tick.
const HOME = { name: 'home', x: -3008, z: -3008 };
const spawn = (who, s) => (c) => c.run(`spawnpoint ${who} ${s.x + 3} -60 ${s.z + 12}`);
// A cell of glass in the Nether with a charged respawn anchor in it; the stands are in the rock of the roof.
const nether = { name: 'nether', x: 320, z: 320, y: 125, get dimension() {
  return world.getDimension('nether');
} };
const inside = `${nether.x + 8} 101 ${nether.z + 12}`;
const STEPS = [
  ['nobody has a spawn point there', () => {}],
  ['A: /spawnpoint at one', spawn(A, S1)],
  ['A: /spawnpoint at two', spawn(A, S2)],
  ['B: /spawnpoint at one', spawn(B, S1)],
  ['A leaves the game', (c) => c.order(A, 'quit'), 300],
  ['A comes back', (c) => c.ask('join', A, 0), 200],
  ['both: /clearspawnpoint', (c) => [A, B].forEach((who) => c.run(`clearspawnpoint ${who}`))],
  ['/setworldspawn at world', (c) => c.run(`setworldspawn ${S3.x + 3} -60 ${S3.z + 12}`)],
  ['A dies and comes back', (c) => c.run(`kill ${A}`), 200],
  ['A is taken home', (c) => c.run(`tp ${A} -3000 -60 -3000`)],
  // The control: a place that comes back is seen again.
  ['B stands at one', (c) => c.run(`tp ${B} ${S1.x + 8} -60 ${S1.z + 12}`), 200],
  ['B gets a bed there', (c) => c.player(B).getComponent('minecraft:inventory').container.setItem(0, c.item('bed')), 20],
  ['B sets the bed', (c) => c.order(B, `use-on ${S1.x + 8} -61 ${S1.z + 14} 1`), 40],
  ['B clicks the bed', (c) => (c.note('bed', `${c.dimension.getBlock({ x: S1.x + 8, y: -60, z: S1.z + 14 }).typeId}`), c.order(B, `use-on ${S1.x + 8} -60 ${S1.z + 14} 1`)), 60],
  ['B is taken home', (c) => (c.note('spawn point', c.player(B).getSpawnPoint() ?? null), c.run(`tp ${B} -3000 -60 -3000`)), 200],
  ['B goes to the Nether', (c) => {
    nether.dimension.runCommand(`fill ${nether.x + 6} 100 ${nether.z + 10} ${nether.x + 10} 104 ${nether.z + 16} glass`);
    nether.dimension.runCommand(`fill ${nether.x + 7} 101 ${nether.z + 11} ${nether.x + 9} 103 ${nether.z + 15} air`);
    nether.dimension.runCommand(`setblock ${nether.x + 8} 101 ${nether.z + 14} respawn_anchor ["respawn_anchor_charge"=2]`);
    c.run(`execute in nether run tp ${B} ${inside}`);
  }, 240],
  ['B clicks the anchor', (c) => c.order(B, `use-on ${nether.x + 8} 101 ${nether.z + 14} 2`), 60],
  ['B is taken home from the Nether', (c) => {
    c.note('spawn point', c.player(B).getSpawnPoint()?.dimension.id ?? null);
    nether.dimension.runCommand(`execute in overworld run tp ${B} -3000 -60 -3000`);
  }, 300],
];
const START = [];
for (const [, , long = 120] of STEPS) START.push((START.at(-1) ?? 0) + (START.length ? (STEPS[START.length - 1][2] ?? 120) : 0));
const END = START.at(-1) + (STEPS.at(-1)[2] ?? 120);
// The Nether has to be there before its area is.
const ready = (c, t) => plant(c, [S1, S2, S3, HOME, nether], t);
let began;
export const scenarios = {
  'spawn points': {
    origin: [-3000, -60, -3000],
    unloaded: true,
    ticks: 1500 + END,
    build() {},
    each(c, t) {
      if (began === undefined) {
        if (ready(c, t)) began = t + 60;
        return;
      }
      const k = t - began;
      if (k < 0 || k >= END) return;
      const n = START.indexOf(k);
      if (n >= 0) {
        c.note('step', STEPS[n][0]);
        STEPS[n][1](c);
      }
      for (const site of [S1, S2, S3, HOME, nether]) c.change(site.name, seen(c, site, world));
      c.change('players', world.getAllPlayers().map((player) => [player.name, Math.round(player.location.x), Math.round(player.location.z)]).sort());
    },
  },
};
