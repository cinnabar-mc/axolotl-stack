// The probe `harness.py` puts into a disposable world: plays the scenarios of `plan.js` side by side
// and prints what it saw as JSON lines.
import { system, world } from '@minecraft/server';
import { Arena, SIZE } from './arena.js';
import { listen } from './events.js';
import { origin } from './origin.js';
import { options, scenarios } from './plan.js';

const QUIET = { doMobSpawning: false, randomTickSpeed: 0, doDayLightCycle: false, doWeatherCycle: false, doInsomnia: false, sendCommandFeedback: false, commandBlockOutput: false };
// BDS cuts long console lines: a row goes in parts and the runner joins them.
const PART = 1500;
const FLUSH = 20;
// BDS lets a script keep 300 chunks ticking at once.
const CHUNKS = 300;
// An arena starts on a chunk border and ticks with one chunk around it.
const area = ({ size: [x, , z] = SIZE }) => (Math.ceil(x / 16) + 2) * (Math.ceil(z / 16) + 2);
let serial = 0;
const print = (row) => {
  const text = JSON.stringify(row);
  const parts = Math.ceil(text.length / PART);
  const id = ++serial;
  for (let i = 0; i < parts; i++) console.warn(`GT ${id} ${i + 1}/${parts} ${text.slice(i * PART, (i + 1) * PART)}`);
};

let playing = [];
let count = 0;
const flush = (arena, last = false) => {
  const { name, rows, events, notes, errors } = arena;
  if (rows.length || events.length || notes.length || errors.length || last)
    print({ arena: name, rows, events, notes, errors, ...(last && { ticks: arena.t }) });
  Object.assign(arena, { rows: [], events: [], notes: [], errors: [] });
};

// Difficulty, time and game rules belong to the whole world: scenarios that want the same ones play together.
const phases = () => {
  const by = new Map();
  const only = new RegExp(options.only);
  for (const [name, scenario] of Object.entries(scenarios)) {
    const { difficulty = 'Normal', time = 6000, rules = {}, repeat = 1 } = scenario;
    const names = Array.from({ length: repeat }, (_, i) => (repeat > 1 ? `${name}@${i + 1}` : name)).filter((one) => only.test(one));
    if (!names.length) continue;
    const key = JSON.stringify({ difficulty, time, rules });
    if (!by.has(key)) by.set(key, { difficulty, time, rules, plays: [] });
    for (const one of names) by.get(key).plays.push([one, scenario]);
  }
  return [...by.values()].flatMap((phase) => {
    const waves = [];
    let room = 0;
    for (const one of phase.plays) {
      const chunks = area(one[1]);
      if (chunks > room || waves.at(-1).plays.length >= options.together) {
        waves.push({ ...phase, plays: [] });
        room = CHUNKS;
      }
      waves.at(-1).plays.push(one);
      room -= chunks;
    }
    return waves;
  });
};

const play = async ({ difficulty, time, rules, plays }) => {
  world.setDifficulty(difficulty);
  world.setTimeOfDay(time);
  const before = {};
  for (const [rule, value] of Object.entries(rules)) {
    before[rule] = world.gameRules[rule];
    world.gameRules[rule] = value;
  }
  const arenas = plays.map(([name, scenario]) => {
    const n = count++;
    return new Arena(name, scenario, origin(n, options.spacing, scenario.dimension, (scenario.size ?? SIZE)[1]), n);
  });
  await Promise.all(arenas.map((arena) => world.tickingAreaManager.createTickingArea(`gt${arena.serial}`, {
    dimension: arena.dimension, from: arena.at([-16, 0, -16]), to: arena.at([Math.ceil(arena.size[0] / 16) * 16 + 15, 0, Math.ceil(arena.size[2] / 16) * 16 + 15]),
  })));
  const guarded = (arena, act) => {
    try {
      return act();
    } catch (error) {
      arena.errors.push(`t=${arena.t} ${error} ${error.stack ?? ''}`);
    }
  };
  for (const arena of arenas) guarded(arena, () => arena.build());
  await system.waitTicks(options.settle);
  const start = system.currentTick + 1;
  for (const arena of arenas) arena.clock = () => system.currentTick - start;
  playing = arenas;
  print({ phase: { difficulty, time, rules }, arenas: arenas.map(({ name }) => name), start });
  await new Promise((resolve) => {
    const timer = system.runInterval(() => {
      const t = system.currentTick - start;
      for (const arena of arenas) {
        if (arena.over) continue;
        arena.t = t;
        guarded(arena, () => arena.read());
        if (t === 0)
          Promise.resolve().then(() => arena.scenario.run?.(arena)).catch((error) => arena.errors.push(`t=${arena.t} ${error} ${error.stack ?? ''}`))
            .then(() => (arena.ran = true));
        const due = arena.waiters.filter(([at]) => at <= t);
        arena.waiters = arena.waiters.filter(([at]) => at > t);
        for (const [, go] of due) go();
        // Without `ticks` a scenario ends when its `run` does.
        if (arena.scenario.ticks ? t >= arena.scenario.ticks : arena.ran || t >= options.limit) {
          if (!arena.ran) arena.errors.push(`t=${t} run() had not ended`);
          arena.over = true;
          flush(arena, true);
          arena.clear();
        } else if ((t + arena.serial) % FLUSH === 0) flush(arena);
      }
      if (arenas.every((arena) => arena.over)) {
        system.clearRun(timer);
        resolve();
      }
    }, 1);
  });
  playing = [];
  for (const arena of arenas) world.tickingAreaManager.removeTickingArea(`gt${arena.serial}`);
  Object.assign(world.gameRules, before);
};

world.afterEvents.worldLoad.subscribe(async () => {
  try {
    const from = Date.now();
    Object.assign(world.gameRules, QUIET);
    listen(() => playing);
    // First of all what should be played: the runner knows then what a broken run did not reach.
    const waves = phases();
    print({ planned: waves.flatMap(({ plays }) => plays.map(([name]) => name)) });
    if (options.wait) while (world.getAllPlayers().length < options.wait) await system.waitTicks(5);
    for (const phase of waves) await play(phase);
    print({ done: count, ticks: system.currentTick, seconds: (Date.now() - from) / 1000 });
  } catch (error) {
    print({ failed: `${error} ${error.stack ?? ''}` });
  }
});
