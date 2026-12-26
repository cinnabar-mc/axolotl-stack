// T2, C17: stasis chambers. A pool of one column of bubbles, 41 deep, over soul sand, an open trapdoor over it, a pearl of its own
// player bobbing in it. The players go where the case says; a scout comes to one chamber after the other and takes
// away the block of redstone that holds the lid open. Who is pulled, where to, what it costs, and does the pearl go on while nobody is near, or nobody online? In a
// second session, after a restart, the rest of the chambers are shut.
import { world } from '@minecraft/server';
import { shared } from './shared.js';

const { players, session } = shared;
const SCOUT = players.at(-1);
const HOME = [-3000, -60, -3000];
export const options = { players, stand: players.map(() => HOME), settle: 40, areas: [], live: true, stop: 9400, rules: ['doimmediaterespawn true'], back: false };
const TOP = -20;
const round = (n) => Math.round(n * 100) / 100;
const out = (who, x, z) => (c) => c.run(`execute in overworld run tp ${who} ${x} -60 ${z}`);
// In creative there: the rock would kill them.
const nether = (who) => (c) => (c.run(`gamemode creative ${who}`), c.run(`execute in nether run tp ${who} 300 120 300`));
// What happens to each thrower between the throw and the lid, by the tick from GONE on.
const FIRST = {
  'at home, 5,000 blocks away': {},
  'in the Nether': { 0: (c, who) => nether(who)(c) },
  'in the Nether and back': { 0: (c, who) => nether(who)(c), 200: (c, who) => (out(who, -3000, -3000)(c), c.run(`gamemode survival ${who}`)) },
  'offline, joins after it landed': { 0: (c, who) => c.order(who, 'quit') },
  'left and joined again': { 0: (c, who) => c.order(who, 'quit'), 400: (c, who, n) => c.ask('join', who, n) },
  'died and came back': { 0: (c, who) => c.run(`kill ${who}`) },
};
const SECOND = ['after a restart, the thrower was there first', 'after a restart, the chamber was loaded first'];
const names = Object.keys(FIRST);
const spot = (n) => [2000 + 1000 * n, 2000];
const at = (n, y, dx = 0, dz = 0) => `${spot(n)[0] + dx} ${y} ${spot(n)[1] + dz}`;
const BUILD = 20;
const EACH = 160;
const GONE = BUILD + 8 * EACH;
// Everybody near a chamber has been gone for a minute by then.
const SHUT = GONE + 1500;
const LOOK = 200;
const pearlOf = (c, n) => c.dimension.getEntities({ type: 'minecraft:ender_pearl' }).find((e) => Math.abs(e.location.x - spot(n)[0]) < 20);
const pose = (who) => {
  const player = world.getAllPlayers().find((one) => one.name === who);
  if (!player) return 'offline';
  const { x, y, z } = player.location;
  return [player.dimension.id.slice(10), round(x), round(y), round(z), player.getComponent('minecraft:health')?.currentValue];
};
const thrower = (n) => players[n % names.length];
const throwIn = (c, n, k) => {
  const who = thrower(n);
  const [x, z] = spot(n);
  if (k === 0) c.run(`execute in overworld run tp ${who} ${x + 4.5} -60 ${z + 0.5}`);
  if (k === 50) {
    c.run(`fill ${at(n, -60, -1, -1)} ${at(n, TOP, 1, 1)} glass`);
    c.run(`fill ${at(n, -60)} ${at(n, TOP)} water`);
    c.run(`setblock ${at(n, TOP + 1)} trapdoor ["open_bit"=true]`);
    c.run(`setblock ${at(n, TOP + 1, 1)} redstone_block`);
  }
  if (k === 55) c.run(`setblock ${at(n, -60)} soul_sand`);
  if (k === 100) {
    c.player(who).getComponent('minecraft:inventory').container.setItem(0, c.item('ender_pearl', 16));
    c.order(who, 'select 0');
    c.order(who, 'look 0 90');
  }
  if (k === 115) c.run(`tp ${who} ${x + 0.5} ${TOP + 7} ${z + 0.5} 0 90`);
  // Not through `order`: its closing sign would make this a use on a block.
  if (k === 119) c.run(`tellraw ${who} {"rawtext":[{"text":"bds-sweep:use"}]}`);
  // Even straight down a pearl drifts 0.026 a tick and ends at the glass: it starts anew, from rest, in the middle.
  if (k === 122) {
    const pearl = pearlOf(c, n);
    pearl?.teleport({ x: x + 0.5, y: TOP + 4, z: z + 0.5 });
    pearl?.clearVelocity();
  }
  if (k === 150) c.run(`tp ${who} ${HOME.join(' ')}`);
  if (k === 145) c.note(`${n} pearl`, pearlOf(c, n) ? round(pearlOf(c, n).location.y - TOP) : 'none');
};
// The range each pearl moved in, and whether it is there, over the ticks since the last call.
const range = {};
const follow = (c) => {
  for (const pearl of c.dimension.getEntities({ type: 'minecraft:ender_pearl' })) {
    const n = Math.round((pearl.location.x - 2000) / 1000);
    const r = (range[n] ??= [99, -99, 0]);
    const y = round(pearl.location.y - TOP);
    r[0] = Math.min(r[0], y);
    r[1] = Math.max(r[1], y);
    r[2]++;
  }
};
const tell = (c, what) => {
  c.note(what, { ...range });
  for (const key of Object.keys(range)) delete range[key];
};
const shut = (c, n, k, name) => {
  if (k === 0) c.run(`tp ${SCOUT} ${at(n, -60, 6, 6)}`);
  if (k === 60) {
    c.note(`${name}: before`, [pose(thrower(n)), pearlOf(c, n) ? round(pearlOf(c, n).location.y - TOP) : 'no pearl']);
    c.run(`setblock ${at(n, TOP + 1, 1)} air`);
    c.last = JSON.stringify(pose(thrower(n)));
  }
  if (k > 60 && k < LOOK - 1) {
    const now = JSON.stringify(pose(thrower(n)));
    if (now !== c.last) c.note(`${name}: moves`, [k - 60, ...[pose(thrower(n))].flat().map((v, i) => (typeof v === 'number' && i < 4 ? round(v - [0, spot(n)[0], TOP, spot(n)[1]][i]) : v))]);
    c.last = now;
  }
  if (k === LOOK - 1) c.note(`${name}: after`, [c.dimension.getBlock({ x: spot(n)[0], y: TOP + 1, z: spot(n)[1] }).permutation.getState('open_bit') ? 'open' : 'shut', pose(thrower(n)), pearlOf(c, n) ? 'the pearl is there' : 'gone']);
};
const ASKED = [[GONE + 700, 'nobody near'], [GONE + 1480, 'nobody near'], [8000, 'nobody online'], [9300, 'nobody online']];
export const scenarios = {
  chambers: {
    origin: HOME,
    unloaded: true,
    ticks: 20000,
    build() {},
    each(c, t) {
      follow(c);
      if (session === 2) {
        if (t === 0) c.note('players', world.getAllPlayers().length);
        for (const when of [100, 107, 180]) if (t === when) (c.note('asked', 'after the restart, nobody online'), c.ask('console', 'querytarget @e[type=ender_pearl]'));
        if (t === 200) tell(c, 'after the restart, nobody online');
        if (t === 200) c.ask('join', SCOUT, players.length - 1);
        // The thrower of the first is there before anybody loads its chamber, that of the second after.
        if (t === 260) c.ask('join', thrower(6), 6 % names.length);
        const at6 = t - 600;
        if (at6 >= 0 && at6 < LOOK) shut(c, 6, at6, SECOND[0]);
        if (t === 850) c.run(`tp ${SCOUT} ${at(7, -60, 6, 6)}`);
        if (t === 1000) c.ask('join', thrower(7), 7 % names.length);
        const at7 = t - 1300;
        if (at7 >= 0 && at7 < LOOK) shut(c, 7, at7, SECOND[1]);
        c.through = t > 1520;
        return;
      }
      const n = Math.floor((t - BUILD) / EACH);
      if (n >= 0 && n < 8) throwIn(c, n, (t - BUILD) % EACH);
      if (t === GONE) tell(c, 'while they were made');
      // Scripts do not see what does not tick; the console does. Its answers are in the log.
      for (const [when, what] of ASKED) if (t === when || t === when + 7) (c.note('asked', what), c.ask('console', 'querytarget @e[type=ender_pearl]'));
      if (t >= GONE) names.forEach((name, i) => FIRST[name][t - GONE]?.(c, players[i], i));
      if (t === SHUT) tell(c, 'a minute with nobody near');
      const m = Math.floor((t - SHUT) / LOOK);
      if (m >= 0 && m < names.length) shut(c, m, (t - SHUT) % LOOK, names[m]);
      const LATER = SHUT + names.length * LOOK;
      if (t === LATER) c.ask('join', players[3], 3);
      if (t === LATER + 160) c.note(`${names[3]}: joined`, pose(players[3]));
      if (t === LATER + 170) for (const player of world.getAllPlayers()) c.order(player.name, 'quit');
      if (t === LATER + 500) (tell(c, 'then'), c.note('online', world.getAllPlayers().length));
      if (t === 9390) tell(c, 'nobody online since');
    },
    over: (c) => session === 2 && c.through,
  },
};
