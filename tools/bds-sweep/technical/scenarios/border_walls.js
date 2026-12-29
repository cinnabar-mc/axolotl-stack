// B14: is a border block an endless wall, or one block 1.5 high? A tower of stone holds three corridors over one row: at the
// row's own height, with the feet 3 above it and 5 below it. The row is border blocks, a cobblestone wall, or nothing.
// A survival member, a creative operator, a cow, an item and an arrow go along x across it, five times each.
export const options = {
  players: ['BDSSweep', 'Placer1', 'Placer2', 'Placer3', 'Placer4', 'Placer5'],
  stand: [...Array(6)].map((_, i) => [30.5 + i, -60, 30.5]), settle: 40,
};
export const scenarios = {};
const ROWS = ['border_block', 'cobblestone_wall', 'air'];
const HEIGHTS = { 'its height': 0, '3 above': 3, '5 below': -5 };
const AT = 6; // the row's x; a corridor runs from 0 to 13
const TRIAL = 60;
const TIMES = 5;
const LURE = 160;
const round = (n) => Math.round(n * 1e3) / 1e3;
const origin = (set, row) => [8 + set * 20, -40, 8 + row * 8];
const tower = (c, row, dz = 0) => {
  c.fill([-1, -7, dz - 1], [14, 6, dz + 3], 'stone');
  for (const [low, high] of [[-5, -3], [0, 1], [3, 5]]) c.fill([0, low, dz], [13, high, dz + 2], 'air');
  for (const z of [0, 1, 2]) c.set([AT, 0, dz + z], row);
};
const spot = (c, x, y, z) => ({ x: c.origin.x + x, y: c.origin.y + y, z: c.origin.z + z });
const place = (c, key, one, dz = 0) => {
  if (!one?.isValid) return c.change(key, 'gone');
  const { x, y, z } = one.location;
  c.change(key, [round(x - c.origin.x), round(y - c.origin.y), round(z - c.origin.z - dz)]);
};

// The players: each has one height of its set of towers for itself. `keys` holds forward and lets BDS and the client
// simulate; `claims` reports 0.2 blocks a tick straight on, whatever is there.
const PLAYS = ROWS.flatMap((row, r) => ['keys', 'claims'].flatMap((way) => [...Array(TIMES)].map((_, n) => ({ row, r, way, n }))));
const WALKED = PLAYS.length * TRIAL;
['survival member', 'creative operator'].forEach((role, set) => Object.entries(HEIGHTS).forEach(([height, y], h) => {
  const name = options.players[set * 3 + h];
  scenarios[`${role}, ${height}`] = {
    origin: origin(set, 0),
    ticks: WALKED + LURE * TIMES,
    build(c) {
      if (h === 0) ROWS.forEach((row, r) => tower(c, row, r * 8));
      if (set) c.ask('console', `op ${name}`);
      c.run(`gamemode ${set ? 'creative' : 'survival'} ${name}`);
    },
    each(c, t) {
      const player = c.player(name);
      if (t === 0) c.note('is', [player.getGameMode(), player.commandPermissionLevel ?? null, player.playerPermissionLevel ?? null]);
      if (t < WALKED) {
        const { row, r, way, n } = PLAYS[Math.floor(t / TRIAL)];
        const at = t % TRIAL;
        const start = spot(c, 3.5, y, r * 8 + 1.5);
        if (at === 0) {
          c.run(`tp ${name} ${start.x} ${start.y} ${start.z} -90 0`);
          c.order(name, 'look -90 0');
        }
        if (at === 10) c.order(name, way === 'keys' ? 'move 1 0' : 'walk 200 0 0 0 40 3');
        if (at === 52 && way === 'keys') c.order(name, 'move 0 0');
        if (at >= 8) place(c, `${row} ${way} ${n}`, player, r * 8);
        return;
      }
      // The cow that walks by itself: a player with wheat beyond the row. Members lure over the border, operators over nothing.
      const at = (t - WALKED) % LURE;
      const n = Math.floor((t - WALKED) / LURE);
      const [row, r] = set ? ['air', 2] : ['border_block', 0];
      if (t === WALKED) {
        const end = spot(c, 11.5, y, r * 8 + 1.5);
        c.run(`gamemode survival ${name}`);
        c.run(`tp ${name} ${end.x} ${end.y} ${end.z} 90 0`);
        c.order(name, 'look 90 0');
        const box = player.getComponent('minecraft:inventory').container;
        for (let i = 0; i < 9; i++) box.setItem(i, c.item('wheat', 1));
      }
      if (at === 10) c.cow = c.dimension.spawnEntity('minecraft:cow', spot(c, 3.5, y, r * 8 + 1.5));
      if (at > 10) place(c, `${row} lured cow ${n}`, c.cow, r * 8);
      if (at === LURE - 1 && c.cow?.isValid) c.cow.remove();
    },
  };
}));

// What is pushed, thrown and shot, in towers of its own.
const SENT = {
  'pushed cow': { make: (c, at) => c.dimension.spawnEntity('minecraft:cow', at), up: 0, push: 0.08 },
  item: {
    make(c, at) {
      const one = c.dimension.spawnItem(c.item('stone', 1), at);
      one.clearVelocity();
      one.applyImpulse({ x: 0.6, y: 0.1, z: 0 });
      return one;
    },
    up: 0.6,
  },
  arrow: {
    make(c, at) {
      const one = c.dimension.spawnEntity('minecraft:arrow', at);
      one.getComponent('minecraft:projectile').shoot({ x: 1.5, y: 0, z: 0 });
      return one;
    },
    up: 0.8,
  },
};
ROWS.forEach((row, r) => Object.entries(HEIGHTS).forEach(([height, y], h) => {
  const plays = Object.keys(SENT).flatMap((kind) => [...Array(TIMES)].map((_, n) => [kind, n]));
  scenarios[`sent over ${row}, ${height}`] = {
    origin: origin(2, r),
    ticks: plays.length * TRIAL,
    build: (c) => h === 0 && tower(c, row),
    each(c, t) {
      if (t >= plays.length * TRIAL) return;
      const [kind, n] = plays[Math.floor(t / TRIAL)];
      const { make, up, push } = SENT[kind];
      const at = t % TRIAL;
      if (at === 2) c.one = make(c, spot(c, 3.5, y + up, 1.5));
      if (at >= 2) place(c, `${row} ${kind} ${n}`, c.one);
      if (push && at > 4 && c.one?.isValid) c.one.applyImpulse({ x: push, y: 0, z: 0 });
      if (at === TRIAL - 1 && c.one?.isValid) c.one.remove();
    },
  };
}));
