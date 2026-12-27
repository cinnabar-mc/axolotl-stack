// Happy ghasts nobody rides: how a hurt one heals by height and weather, whom it comes to, where a rider gets off, who is pushed.
import { attempt, board, equip, has, spot, unseat, value } from './lib.js';

const LONG = 1290;
// A pen of barriers `y` blocks up; the script API reads arenas only near the ground, so everything is noted.
const heal = (heights, { weather = 'clear', time, roof, baby, still }) => ({
  time, size: [16, 6, 16], walls: false,
  build: (a) => {
    a.run(`weather ${weather} 1000000`, false);
    for (const y of heights) {
      const [low, top] = [y + 60 - 1, y + 60 + 6];
      a.run(`fill ${a.text([0, low, 0])} ${a.text([10, top, 10])} barrier hollow`, false);
      if (!roof) a.run(`fill ${a.text([1, top, 1])} ${a.text([9, top, 9])} air`, false);
      if (roof) a.run(`fill ${a.text([0, top, 0])} ${a.text([10, top, 10])} stone`, false);
    }
  },
  run: async (a) => {
    const player = a.player([13, 0, 13]);
    const all = heights.map((y) => {
      const ghast = a.dimension.spawnEntity('minecraft:happy_ghast', a.middle([5, y + 60, 5]), { initialPersistence: true, spawnEvent: baby ? 'minecraft:spawn_baby' : 'minecraft:spawn_adult' });
      return [y, ghast];
    });
    await a.wait(20);
    for (const [, ghast] of all) ghast.applyDamage(12);
    const last = new Map();
    const seen = new Map(all.map(([y]) => [y, []]));
    for (let i = 0; i < LONG; i++) {
      for (const [y, ghast] of all) {
        const hp = attempt(() => value(ghast, 'health')) ?? null;
        if (last.get(y) !== hp) (last.set(y, hp), seen.get(y).push([a.t, hp, attempt(() => Math.round((ghast.location.y) * 100) / 100)]));
      }
      await a.wait(1);
    }
    for (const [y, ghast] of all) a.note('heals', [y, seen.get(y), attempt(() => spot(a, ghast, 2))]);
    for (const [, ghast] of all) attempt(() => ghast.remove());
    a.note('time', [weather, attempt(() => a.dimension.getWeather())]);
    player.disconnect();
  },
});
// Held at a height by a teleport each tick: the edges of the band of clouds, and whose clock the healing follows.
const held = (heights, { baby, late = 0, roof, weather } = {}) => ({
  time: 6000, size: [16, 6, 16], walls: false,
  build: (a) => {
    if (weather) a.run(`weather ${weather} 1000000`, false);
    heights.forEach((y, n) => roof && a.run(`fill ${a.text([0, y + 66, n * 6])} ${a.text([8, y + 66, n * 6 + 5])} stone`, false));
  },
  run: async (a) => {
    a.player([13, 0, 13]);
    await a.wait(late);
    const all = heights.map((y, n) => [y, a.dimension.spawnEntity('minecraft:happy_ghast', a.at([4, y + 60, n * 6 + 3]), { initialPersistence: true, spawnEvent: baby ? 'minecraft:spawn_baby' : 'minecraft:spawn_adult' }), n, []]);
    const from = a.t;
    await a.wait(1);
    for (const [, ghast] of all) ghast.applyDamage(12);
    let last = new Map();
    for (let i = 0; i < 640; i++) {
      for (const [y, ghast, n, seen] of all) {
        ghast.teleport(a.at([4, y + 60, n * 6 + 3]));
        ghast.clearVelocity();
        const hp = value(ghast, 'health');
        if (last.get(ghast) !== hp) (last.set(ghast, hp), seen.push([a.t - from, hp]));
      }
      await a.wait(1);
    }
    for (const [y, ghast, , seen] of all) (a.note('held', [y, seen.length, seen.slice(0, 5)]), ghast.remove());
  },
});
const air = { size: [40, 30, 40] };
const come = (item, { distance = 12, wall, up = 6, harness, kind = 'minecraft:spawn_adult' }) => ({
  ...air,
  build: (a) => wall && a.fill([0, 0, 18], [39, 28, 18], 'stone'),
  run: async (a) => {
    const ghast = a.spawn('happy_ghast', [20, up, 10], { label: 'ghast', spawnEvent: kind });
    const player = a.player([20, 0, 10 + distance]);
    if (harness) await equip(a, ghast, player);
    a.hold(player, item);
    const rows = [];
    for (let i = 0; i < 400; i++) (i % 4 === 0 && rows.push([...spot(a, ghast, 2), Math.round(ghast.getRotation().y)]), await a.wait(1));
    a.note('way', rows);
    a.note('player', spot(a, player, 2));
  },
});
const off = (how) => ({
  ...air,
  build: (a) => how === 'ceiling' && a.fill([12, 10, 12], [28, 10, 28], 'stone'),
  run: async (a) => {
    const ghast = a.spawn('happy_ghast', [20, 5, 20], { label: 'ghast', spawnEvent: 'minecraft:spawn_adult' });
    await a.wait(3);
    const riders = [0, 1, 2, 3].map((n) => a.player([2 + n, 0, 2], { label: `rider${n}` }));
    await equip(a, ghast, riders[0]);
    for (const rider of riders) (a.note('on', board(ghast, rider)), await a.wait(3));
    const rel = (p) => { const [g, q] = [ghast.location, p.location]; return [q.x - g.x, q.y - g.y, q.z - g.z].map((v) => Math.round(v * 1e3) / 1e3); };
    a.note('seats', [riders.map(rel), Math.round(ghast.getRotation().y)]);
    for (const rider of riders) {
      attempt(() => ghast.getComponent('minecraft:rideable').ejectRider(rider));
      await a.wait(1);
      a.note('off', [rel(rider), spot(a, ghast, 3)]);
      const from = spot(a, ghast, 3);
      await a.wait(12);
      a.note('later', [rel(rider), from, spot(a, ghast, 3), has(ghast, 'is_collidable')]);
    }
    // How long it stays once the last one left, and is it solid to mobs?
    const cow = a.spawn('cow', [20, 14, 20], { label: 'cow' });
    cow.teleport({ x: ghast.location.x, y: ghast.location.y + 5, z: ghast.location.z });
    await a.wait(40);
    a.note('cow', [rel(cow), has(ghast, 'is_collidable'), value(ghast, 'movement')]);
    const from = a.t;
    for (const rider of riders) rider.teleport(a.middle([2, 0, 2]));
    await a.until(() => value(ghast, 'movement') > 0, 200);
    a.note('moves again', a.t - from);
    // A blow while it may not move, and later.
    unseat(ghast);
  },
});
const mates = (kinds) => ({
  size: [48, 30, 48],
  run: async (a) => {
    const baby = a.spawn('happy_ghast', [24, 4, 24], { label: 'baby', spawnEvent: 'minecraft:spawn_baby' });
    const others = kinds.map(([kind, at]) => (kind === 'player' ? a.player(at) : a.spawn(kind, at, { label: kind })));
    const rows = [];
    for (let i = 0; i < 600; i++) (i % 5 === 0 && rows.push([a.t, spot(a, baby, 2), Math.round(baby.getRotation().y), ...others.map((e) => attempt(() => spot(a, e, 1)))]), await a.wait(1));
    a.note('way', rows);
  },
});
const wet = (kind, baby) => ({
  size: [16, 16, 16],
  build: (a) => a.fill([0, 0, 0], [15, 6, 15], 'water'),
  run: async (a) => {
    const mob = a.spawn(kind, [8, 1, 8], { label: 'mob', spawnEvent: baby ? 'minecraft:spawn_baby' : 'minecraft:spawn_adult' });
    const rows = [];
    for (let i = 0; i < 160; i++) (rows.push([spot(a, mob, 3)[1], Math.round(mob.getVelocity().y * 1e4) / 1e4]), await a.wait(1));
    a.note('rises', rows);
  },
});
const LEVELS = [100, 186, 189, 192, 196, 199, 250];
export const scenarios = {
  'edge low': held([187.5, 187.9, 188.1]), 'edge high': held([195.9, 196.1, 197]), 'edge highest': held([196.5, 198]), 'edge late': held([190, 150], { late: 7 }), 'edge baby': held([190.8, 191.2, 150], { baby: true }),
  'heal clear': heal([...LEVELS], { time: 6000 }), 'heal clear roof': heal([190], { time: 6000, roof: true }),
  'heal clear edges': heal([187, 194, 203], { time: 6000 }), 'heal baby': heal([100, 190], { time: 6000, baby: true }),
  'tempt snowball': come('snowball', {}), 'tempt wall': come('snowball', { wall: true, distance: 14 }), 'tempt level': come('snowball', { up: 1 }),
  'tempt harnessed harness': come('red_harness', { harness: true }), 'tempt harnessed snowball': come('snowball', { harness: true }),
  'no tempt': come('stick', {}), 'tempt high': come('snowball', { up: 15, distance: 6 }),
  off: off('open'), 'off ceiling': off('ceiling'),
  'mates cow': mates([['cow', [12, 0, 24]]]), 'mates player and cow': mates([['cow', [20, 0, 24]], ['player', [36, 0, 24]]]), 'mates none': mates([]), 'mates two cows': mates([['cow', [12, 0, 24]], ['pig', [36, 0, 24]]]),
  'wet ghast': wet('happy_ghast'), 'wet baby': wet('happy_ghast', true),
};
// The weather is the whole world's: another file.
export const wetScenes = {
  'held rain': held([100, 210], { weather: 'rain' }), 'held rain roof': held([100, 190], { weather: 'rain', roof: true }), 'held rain baby': held([100], { weather: 'rain', baby: true }),
  'heal rain': heal([...LEVELS], { time: 6000, weather: 'rain' }), 'heal rain roof': heal([100, 190], { time: 6000, weather: 'rain', roof: true }),
  'heal rain baby': heal([100], { time: 6000, weather: 'rain', baby: true }),
};
