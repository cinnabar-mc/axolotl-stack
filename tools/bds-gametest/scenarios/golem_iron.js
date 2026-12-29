// The iron golem: its blows, what makes it a target, the village it defends, its poppy and its walks.
import { world } from '@minecraft/server';
import { attempt, round } from '../arena.js';

const health = (e) => e.getComponent('minecraft:health');
// Far more health than it needs, so that a blow never kills and every damage is seen whole.
const tough = (e) => {
  e.addEffect('health_boost', 999999, { amplifier: 200, showParticles: false });
  return e;
};
const refill = (e) => e.isValid && health(e).setCurrentValue(health(e).effectiveMax);
// A script reaches no hand of a mob.
const disarm = (e) => e.runCommand('replaceitem entity @s slot.weapon.mainhand 0 air');
const still = (e) => e.addEffect('slowness', 999999, { amplifier: 200, showParticles: false });

export const scenarios = {};

// Blows: a monster that stands and is made whole again. A spider and a skeleton have no armour or resistance of their own.
for (const kind of ['husk', 'skeleton', 'pillager']) scenarios[`blows ${kind}`] = {
  repeat: kind === 'husk' ? 25 : 8, size: [15, 10, 15], ticks: 450,
  run: async (a) => {
    const golem = a.spawn('iron_golem', [5, 0, 7], { label: 'golem' });
    const foe = await a.grown(kind, [9, 0, 7], { label: 'foe' });
    tough(foe); tough(golem);
    disarm(foe);
    for (let t = 0; t < 445; t++) { if (t % 10 === 0) { refill(foe); refill(golem); } await a.wait(1); }
  },
};

// Through a thin wall, over which it can't see but for the fence: the golem has its target, then the wall comes between them. Only the pigman is held, close
// behind it: a golem that is put somewhere every tick hits nobody.
for (const [wall, x] of [['none', 4.4], ['oak_fence', 3.93], ['glass_pane', 3.87], ['iron_bars', 3.87]]) scenarios[`wall ${wall}`] = {
  repeat: 6, size: [7, 8, 7], ticks: 300,
  run: async (a) => {
    const golem = tough(a.spawn('iron_golem', [1, 0, 3], { label: 'golem' }));
    const foe = tough(await a.grown('zombie_pigman', [5, 0, 3], { label: 'foe' }));
    disarm(foe);
    await a.until(() => golem.target?.id === foe.id, 100);
    if (wall !== 'none') a.fill([3, 0, 0], [3, wall === 'oak_fence' ? 0 : 5, 6], wall);
    await a.wait(1);
    a.note('wall');
    for (let t = 0; t < 180; t++) {
      foe.teleport({ x: a.origin.x + x, y: a.origin.y, z: Math.min(Math.max(golem.location.z, a.origin.z + 0.5), a.origin.z + 6.5) }); refill(foe); refill(golem);
      await a.wait(1);
    }
  },
};

// Pushed: the golem in a pit two deep, a pigman on the rim kept against it or half a block off. It can't get up there, so no goal that asks for a way
// takes the pigman. `bars`: in a lane beside iron bars, the pigman behind them: touched and to be reached around their end, but not seen.
// Only the pigman is moved: a golem that is put somewhere every few ticks takes no target at all.
for (const [name, gap, kind = 'zombie_pigman'] of [['touching', 0.05], ['overlapping', -0.2], ['bars', 0], ['apart', 0.6], ['creeper', 0.05, 'creeper']]) scenarios[`push ${name}`] = {
  repeat: name === 'creeper' || name === 'apart' ? 2 : 9, size: [8, 7, 8], limit: 700,
  build: (a) => {
    if (name === 'bars') { a.fill([1, 0, 0], [1, 5, 7], 'stone'); a.fill([3, 0, 0], [3, 5, 5], 'iron_bars'); return; }
    a.fill([0, 0, 0], [7, 1, 7], 'stone'); a.fill([3, 0, 3], [4, 1, 4], 'air');
  },
  run: async (a) => {
    const bars = name === 'bars';
    const golem = a.spawn('iron_golem', bars ? [2, 0, 3] : [3, 0, 3], { label: 'golem' });
    if (bars) golem.teleport(a.at([2.72, 0, 3.5]));
    const foe = await a.grown(kind, bars ? [6, 0, 3] : [6, 2, 3], { label: 'foe' });
    tough(foe);
    const beside = () => { const at = golem.location; return bars ? { ...at, x: a.origin.x + 3.87 } : { ...at, x: at.x - 1.0 - gap, y: a.origin.y + 2 }; };
    a.note('from');
    for (let t = 0; t < 600 && !golem.target && golem.location.z < a.origin.z + 5; t++) { foe.teleport(beside()); await a.wait(1); }
    a.note('target', golem.target ? a.labels.get(golem.target.id) : null);
  },
};

// The path it takes to a monster that cannot walk: over a step, or round it (`gap` blocks aside); stone beside grass (`strip` blocks aside).
for (const gap of [1, 2, 3, 4, 5, 6, 8]) scenarios[`path step ${gap}`] = {
  repeat: 2, size: [16, 8, 22], ticks: 260,
  build: (a) => { a.fill([8, 0, 11 - gap], [8, 0, 21], 'grass_block'); },
  run: async (a) => {
    a.spawn('iron_golem', [2, 0, 11], { label: 'golem' });
    still(tough(await a.grown('zombie_pigman', [14, 0, 11], { label: 'foe' })));
  },
};
for (const strip of [0, 1, 2, 3, 4]) scenarios[`path strip ${strip}`] = {
  repeat: 2, size: [18, 8, 15], ticks: 300,
  build: (a) => { if (strip) a.fill([2, -1, 7 + strip], [15, -1, 7 + strip], 'grass_path'); },
  run: async (a) => {
    a.spawn('iron_golem', [2, 0, 7], { label: 'golem' });
    still(tough(await a.grown('zombie_pigman', [15, 0, 7], { label: 'foe' })));
  },
};
// A target it cannot get to: a skeleton that shoots it from a pillar.
scenarios['pillar'] = {
  repeat: 4, size: [32, 14, 32], ticks: 900,
  build: (a) => a.fill([16, 0, 16], [16, 5, 16], 'stone'),
  run: async (a) => {
    const golem = tough(a.spawn('iron_golem', [4, 0, 16], { label: 'golem' }));
    const foe = tough(a.spawn('skeleton', [16, 6, 16], { label: 'foe' }));
    still(foe);
    for (let t = 0; t < 890; t++) { foe.teleport(a.middle([16, 6, 16])); if (t % 20 === 0) refill(golem); await a.wait(1); }
  },
};

// ---- villages
// A golem somebody summoned is no member of a village, with `minecraft:from_village` neither: these wait for one the village makes. Twenty beds, ten villagers
// with a composter each.
const bed = (a, [x, y, z]) => {
  // The head first: a lone foot breaks, a lone head stays until its neighbour changes.
  const half = (head) => ({ direction: 3, head_piece_bit: head, occupied_bit: false });
  a.set([x + 1, y, z], 'bed', half(true)); a.set([x, y, z], 'bed', half(false)); a.set([x + 1, y, z], 'bed', half(true));
};
const JOBS = ['fletching_table', 'cartography_table', 'smithing_table', 'stonecutter_block', 'composter', 'barrel', 'smoker', 'blast_furnace', 'loom', 'brewing_stand'];
const settle = (a) => {
  for (let n = 0; n < 20; n++) bed(a, [2 + 3 * (n % 5), 0, 3 + 2 * Math.floor(n / 5)]);
  for (let n = 0; n < 10; n++) a.set([20 + 2 * (n % 5), 0, 4 + 6 * Math.floor(n / 5)], JOBS[n]);
  return Array.from({ length: 10 }, (_, n) => a.spawn('villager_v2', [3 + 3 * (n % 5), 0, 13 + 2 * Math.floor(n / 5)], { label: 'villager', spawnEvent: 'minecraft:spawn_from_village' }));
};
const golems = (a) => a.dimension.getEntities({ type: 'minecraft:iron_golem', location: a.at([-20, -4, -20]), volume: { x: 72, y: 30, z: 72 } });
const said = (a, one) => (one.target ? a.labels.get(one.target.id) ?? one.target.typeId : null);

// Players who each hit a villager so often, before there is a golem; then each in turn, for `STAY` ticks, before the golem the village made. Villages
// nearer than 97 blocks are one: an empty arena lies between two.
// Slimes come up on a flat world, and a golem would rather have them.
const clean = (a) => { for (const e of a.dimension.getEntities({ families: ['monster'], location: a.at([16, 0, 16]), maxDistance: 90 })) e.remove(); };
const PLAYERS = [['15', 15], ['17', 17], ['18', 18], ['19', 19], ['20', 20], ['21', 21], ['22', 22], ['24', 24], ['24 creative', 24, 'Creative']];
const STAY = 200;
for (const [n, difficulty] of ['Normal', 'Normal', 'Normal', 'Peaceful', 'Peaceful', 'Peaceful'].entries()) scenarios[`gap ${difficulty} ${n}`] = { difficulty, time: 2000, rules: { doMobSpawning: true }, ticks: 1 }, scenarios[`standing ${difficulty} ${n}`] = {
  difficulty, time: 2000, size: [32, 8, 32], limit: 5000, each: clean, rules: { doMobSpawning: true },
  run: async (a) => {
    const people = settle(a);
    await a.wait(300);
    const all = PLAYERS.map(([label, blows, mode = 'Survival'], i) => ({ label, blows, mode, landed: 0, one: tough(a.player([10 + i * 2, 0, 16], { label, mode })) }));
    await a.wait(5);
    for (let n = 0; n < 24; n++) {
      all.forEach((p, i) => {
        if (n >= p.blows) return;
        const victim = people[i];
        tough(victim); refill(victim);
        const before = health(victim).currentValue;
        p.one.attackEntity(victim);
        p.landed += Number(health(victim).currentValue < before);
      });
      await a.wait(11);
    }
    a.note('ids', Object.fromEntries(all.map((p) => [p.label, p.one.id])));
    a.note('landed', Object.fromEntries(all.map((p) => [p.label, p.landed])));
    // Out of the game while the others are asked.
    const away = (p) => p.one.setGameMode('Spectator');
    all.forEach(away);
    a.note('golem', (await a.until(() => golems(a).length, 3000)) ? a.local(golems(a)[0].location) : null);
    const [golem] = golems(a);
    if (!golem) return;
    tough(golem);
    for (const p of all) {
      const near = golem.location;
      p.one.teleport({ x: near.x + (near.x > a.origin.x + 16 ? -6 : 6), y: a.origin.y, z: near.z });
      refill(p.one); p.one.setGameMode(p.mode); refill(p.one);
      a.note('comes', p.label);
      let took = null;
      for (let t = 0; t < STAY && took === null; t++) { refill(p.one); if (golem.target) took = [t, said(a, golem)]; await a.wait(1); }
      a.note('taken', took);
      a.note('there', { health: round(health(p.one).currentValue), away: round(Math.hypot(p.one.location.x - golem.location.x, p.one.location.z - golem.location.z)) });
      if (took) for (let t = 0; t < 40; t++) { refill(p.one); await a.wait(1); }
      away(p);
      await a.wait(20);
      a.note('left', said(a, golem));
    }
  },
};
// The same players again, but each hits a villager once more before the golem's eyes, 100 ticks after it came: is it the standing, the fresh blow, or both?
// At last the worst comes back, who does nothing.
for (let n = 0; n < 4; n++) scenarios[`gap alarm ${n}`] = { time: 2000, rules: { doMobSpawning: true }, ticks: 1 }, scenarios[`alarm ${n}`] = {
  time: 2000, size: [32, 8, 32], limit: 6000, each: clean, rules: { doMobSpawning: true },
  run: async (a) => {
    const people = settle(a);
    await a.wait(300);
    // Blows before there is a golem; the one before its eyes comes to it.
    const all = [['0', 0], ['12', 12], ['13', 13], ['14', 14], ['15', 15], ['17', 17], ['24', 24], ['25 idle', 25]].map(([label, blows], i) => ({ label, blows, one: tough(a.player([10 + i * 2, 0, 16], { label })) }));
    await a.wait(5);
    for (const e of people) tough(e);
    for (let n = 0; n < 25; n++) { all.forEach((p, i) => { if (n < p.blows) { refill(people[i]); p.one.attackEntity(people[i]); } }); await a.wait(11); }
    const away = (p) => p.one.setGameMode('Spectator');
    all.forEach(away);
    a.note('golem', (await a.until(() => golems(a).length, 3000)) ? a.local(golems(a)[0].location) : null);
    const [golem] = golems(a);
    if (!golem) return;
    tough(golem);
    const watch = async (p, ticks) => {
      for (let t = 0; t < ticks; t++) { refill(p.one); if (golem.target) return [t, said(a, golem)]; await a.wait(1); }
      return null;
    };
    for (const p of [...all, all.at(-1)]) {
      const near = golem.location;
      p.one.teleport({ x: near.x + (near.x > a.origin.x + 16 ? -5 : 5), y: a.origin.y, z: near.z });
      refill(p.one); p.one.setGameMode('Survival'); refill(p.one);
      a.note('comes', p.label);
      let took = await watch(p, 100);
      a.note('idle', took);
      if (!took && !p.label.includes('idle')) {
        const victim = people.filter((e) => e.isValid)[0];
        refill(victim);
        const before = health(victim).currentValue;
        p.one.attackEntity(victim);
        a.note('blow', round(before - health(victim).currentValue));
        took = await watch(p, 200);
        a.note('after it', took);
      }
      if (took) await a.wait(40);
      away(p);
      await a.wait(20);
    }
  },
};
// What the village has on record (play it with `--keep-world`: nothing is taken away at the end, `records.py` reads the world), and that a golem, one of
// nobody's village here, does turn on such a player who hits it.
scenarios.records = {
  time: 2000, size: [32, 8, 32], limit: 900,
  run: async (a) => {
    const people = settle(a);
    await a.wait(300);
    const all = [[14, 0], [15, 1], [16, 2], [24, 3]].map(([blows, i]) => ({ blows, victim: tough(people[i]), one: tough(a.player([10 + i * 2, 0, 16], { label: `${blows}` })) }));
    await a.wait(5);
    for (let n = 0; n < 24; n++) { for (const p of all) if (n < p.blows) { refill(p.victim); p.one.attackEntity(p.victim); } await a.wait(11); }
    a.note('ids', Object.fromEntries(all.map((p) => [p.one.id, p.blows])));
    const golem = tough(a.spawn('iron_golem', [16, 0, 20], { label: 'golem' }));
    await a.wait(60);
    a.note('unprovoked', said(a, golem));
    all[0].one.attackEntity(golem);
    await a.wait(10);
    a.note('hit', said(a, golem));
    a.clear = () => {};
  },
};
// Where the golem a village made goes at night, by day, and from 20 and 45 blocks outside the village's bounds (which are 65 blocks wide). A third golem
// that somebody summoned is there too.
for (let n = 0; n < 3; n++) scenarios[`gap walks ${n}`] = { time: 2000, rules: { doMobSpawning: true }, ticks: 1 }, scenarios[`walks ${n}`] = {
  time: 2000, size: [48, 8, 32], limit: 6000, walls: false, rules: { doMobSpawning: true },
  run: async (a) => {
    const [victim] = settle(a);
    await a.wait(300);
    const bad = tough(a.player([20, 0, 16], { label: 'bad' }));
    await a.wait(3);
    refill(bad); tough(victim);
    for (let n = 0; n < 26; n++) { refill(victim); bad.attackEntity(victim); await a.wait(11); }
    bad.setGameMode('Spectator');
    a.set([30, 0, 25], 'bell'); a.set([40, 0, 6], 'grindstone'); bed(a, [40, 0, 25]);
    a.read = () => {};
    let golem;
    await a.until(() => { [golem] = golems(a).filter((g) => g.isValid); return golem; }, 2600);
    a.note('golem', golem ? a.local(golem.location) : null);
    const born = a.t;
    await a.until(() => a.t >= 2650, 2700);
    if (!golem) return;
    const summoned = a.dimension.spawnEntity('minecraft:iron_golem', a.middle([20, 0, 20]), { initialPersistence: true, spawnEvent: 'minecraft:from_village' });
    const walk = async (label, ticks) => { const way = { golem: [], summoned: [] }; for (let t = 0; t < ticks; t++) { clean(a); if (t % 20 === 0) for (const [k, g] of [['golem', golem], ['summoned', summoned]]) if (g.isValid) way[k].push(a.local(g.location).map((v) => Math.round(v * 10) / 10)); await a.wait(1); } a.note(label, way); };
    world.setTimeOfDay(18000);
    await walk('night', 1200);
    world.setTimeOfDay(2000);
    await walk('day', 400);
    for (const far of [55, 80]) {
      for (const g of [golem, summoned]) if (g.isValid) g.teleport(a.middle([2 + far, 0, g === golem ? 6 : 14]));
      await walk(`out ${far}`, 500);
    }
    // The player the village thinks worst of, before a golem that has lived there for long.
    for (const g of [golem, summoned]) if (g.isValid) g.teleport(a.middle([20, 0, g === golem ? 16 : 20]));
    await a.until(() => a.t - born > 2600, 2600);
    for (let n = 0; n < 20; n++) await a.wait(1);
    refill(bad); bad.setGameMode('Survival'); refill(bad);
    const near = golem.location;
    bad.teleport({ x: near.x + 5, y: a.origin.y, z: near.z });
    let took = null;
    for (let t = 0; t < 400 && !took; t++) { clean(a); refill(bad); for (const [k, g] of [['golem', golem], ['summoned', summoned]]) if (g.isValid && g.target) took = [k, t, g.target.typeId]; await a.wait(1); }
    a.note('bad', { age: a.t - born, took, health: round(health(bad).currentValue), away: round(Math.hypot(bad.location.x - golem.location.x, bad.location.z - golem.location.z)) });
    // And one who hits it.
    bad.attackEntity(golem);
    await a.wait(5);
    a.note('hits it', golem.target?.typeId ?? null);
  },
};
