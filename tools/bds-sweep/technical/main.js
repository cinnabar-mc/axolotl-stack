// The probe that `tools/bds-sweep/technical.py` puts into a world as a behaviour pack. It builds
// every scenario of one group in its own cell from commands, reads what the scenario watches once
// per tick and prints what changed. It only uses BDS's public script API and commands.
import { BlockPermutation, ItemStack, system, world } from '@minecraft/server';
import { scenarios, options } from './plan.js';
import { shared } from './shared.js';

const OUT = 'TECH ';
const print = (row) => {
  // BDS cuts very long console lines: rows are split, the runner joins them.
  const text = JSON.stringify(row);
  const size = 1500;
  const parts = Math.ceil(text.length / size);
  const id = (print.id = (print.id ?? 0) + 1);
  for (let i = 0; i < parts; i++) console.warn(`${OUT}${id} ${i + 1}/${parts} ${text.slice(i * size, (i + 1) * size)}`);
};
const id = (name) => (name.includes(':') ? name : `minecraft:${name}`);
const short = (name) => name.replace(/^minecraft:/, '');
const round = (n) => Math.round(n * 1e4) / 1e4;
const stack = (item) => (item ? `${short(item.typeId)}*${item.amount}` : '');
const attempt = (read) => {
  try {
    return read();
  } catch (error) {
    return undefined;
  }
};

class Cell {
  constructor(name, scenario, origin, dimension) {
    Object.assign(this, { name, scenario, origin, dimension, rows: [], last: new Map(), errors: [], t: undefined });
  }
  at([x, y, z]) {
    return { x: this.origin.x + x, y: this.origin.y + y, z: this.origin.z + z };
  }
  text(offset) {
    const { x, y, z } = this.at(offset);
    return `${x} ${y} ${z}`;
  }
  // Every action a scenario takes goes through `run`, so that a refused one spoils the scenario loudly.
  run(command, needed = true) {
    try {
      const { successCount } = this.dimension.runCommand(command);
      if (needed && successCount === 0) this.errors.push(`t=${this.t} no effect: ${command}`);
      return successCount;
    } catch (error) {
      this.errors.push(`t=${this.t} ${command}: ${error}`);
      return 0;
    }
  }
  block(offset) {
    return this.dimension.getBlock(this.at(offset));
  }
  // A block with its updates, as `/setblock` places it.
  set(offset, name, states = {}) {
    const text = Object.entries(states).map(([k, v]) => `"${k}"=${typeof v === 'string' ? `"${v}"` : v}`);
    this.run(`setblock ${this.text(offset)} ${name} [${text.join(',')}]`, false);
    const now = attempt(() => this.block(offset)?.typeId);
    if (now !== id(name)) this.errors.push(`t=${this.t} ${name} at ${offset} is ${now}`);
    return this;
  }
  fill(low, high, name) {
    // Outside the chunks that tick `/fill` does nothing and says so to nobody.
    for (const corner of [low, high, [low[0], low[1], high[2]], [high[0], low[1], low[2]]])
      if (!attempt(() => this.block(corner))) {
        this.errors.push(`t=${this.t} fill of ${name}: ${corner} is not loaded`);
        return this;
      }
    this.run(`fill ${this.text(low)} ${this.text(high)} ${name}`, false);
    return this;
  }
  container(offset) {
    return this.block(offset)?.getComponent('minecraft:inventory')?.container;
  }
  put(offset, slot, name, amount = 1) {
    this.container(offset).setItem(slot, name ? new ItemStack(id(name), amount) : undefined);
  }
  item(name, amount = 1) {
    return new ItemStack(id(name), amount);
  }
  drop(offset, name, amount = 1, velocity = { x: 0, y: 0, z: 0 }) {
    const { x, y, z } = this.at(offset);
    const item = this.dimension.spawnItem(new ItemStack(id(name), amount), { x: x + 0.5, y: y + 0.1, z: z + 0.5 });
    item.clearVelocity();
    item.applyImpulse(velocity);
    return item;
  }
  summon(name, offset, extra = '') {
    const { x, y, z } = this.at(offset);
    this.run(`summon ${name} ${x + 0.5} ${y} ${z + 0.5} ${extra}`.trim());
  }
  player(name) {
    return world.getAllPlayers().find((player) => player.name === name);
  }
  // An order to a scripted client (`tools/bds-sweep/README.md`, "Scripted client controls").
  order(name, text) {
    // The client reads words, and the last one keeps the end of the chat line: a lone `;` takes that part.
    // `use` alone is the held item; anything behind it would be read as a block.
    const line = text === 'use' ? text : `${text} ;`;
    this.run(`tellraw ${name} ${JSON.stringify({ rawtext: [{ text: `bds-sweep:${line}` }] })}`);
  }
  // What only the runner can do (`follow` in technical.py): `ask('console', 'op X')`, `ask('join', 'X', 2)`.
  ask(...what) {
    this.note('ask', what);
    print({ ask: what });
  }
  // A line in every client's capture, so that a packet's place between two is known.
  mark(label) {
    this.note('mark', label);
    this.run(`tellraw @a {"rawtext":[{"text":"bds-sweep:mark ${this.name} ${label} ;"}]}`);
  }
  // What a player carries, slot by slot (the empty ones left out), and its experience.
  carried(name) {
    const player = this.player(name);
    const box = attempt(() => player?.getComponent('minecraft:inventory')?.container);
    if (!box) return 'gone';
    const held = {};
    for (let i = 0; i < box.size; i++) if (box.getItem(i)) held[i] = stack(box.getItem(i));
    return held;
  }
  entities(box = this.scenario.entities) {
    const [low, high] = box;
    const from = this.at(low);
    return this.dimension.getEntities({
      location: from,
      volume: { x: high[0] - low[0] + 1 - 1e-3, y: high[1] - low[1] + 1 - 1e-3, z: high[2] - low[2] + 1 - 1e-3 },
    });
  }
  stackOf(entity) {
    return stack(attempt(() => entity.getComponent('minecraft:item')?.itemStack));
  }
  note(kind, value) {
    this.rows.push([this.t, kind, value]);
  }
  change(key, value) {
    const text = JSON.stringify(value) ?? 'null';
    if (this.last.get(key) === text) return;
    this.last.set(key, text);
    this.rows.push([this.t, key, value ?? null]);
  }
  describe(offset) {
    const block = attempt(() => this.block(offset));
    if (!block) return 'unloaded';
    const states = attempt(() => block.permutation.getAllStates()) ?? {};
    const keep = this.scenario.states;
    const shown = Object.entries(states).filter(([k]) => !keep || keep.includes(k)).map(([k, v]) => `${short(k)}=${v}`);
    return short(block.typeId) + (shown.length ? `[${shown.join(',')}]` : '') + (attempt(() => block.isWaterlogged) ? ' in water' : '');
  }
  read() {
    if (this.t < (this.scenario.watch ?? 0)) return;
    const { blocks = {}, containers = {}, power = {}, entities, holds } = this.scenario;
    for (const [name, offset] of Object.entries(blocks)) this.change(name, this.describe(offset));
    for (const [name, offset] of Object.entries(power))
      this.change(`power ${name}`, attempt(() => this.block(offset).getRedstonePower()) ?? null);
    for (const [name, offset] of Object.entries(containers)) {
      const box = attempt(() => this.container(offset));
      const slots = [];
      for (let i = 0; box && i < box.size; i++) slots.push(stack(box.getItem(i)));
      while (slots.length && slots.at(-1) === '') slots.pop();
      this.change(`in ${name}`, box ? slots : 'none');
    }
    if (entities) {
      const seen = {};
      for (const entity of attempt(() => this.entities()) ?? []) {
        if (!entity.isValid) continue;
        const { x, y, z } = entity.location;
        const row = [round(x - this.origin.x), round(y - this.origin.y), round(z - this.origin.z)];
        const v = attempt(() => entity.getVelocity());
        if (v) row.push(round(v.x), round(v.y), round(v.z));
        const item = attempt(() => entity.getComponent('minecraft:item')?.itemStack);
        const health = attempt(() => entity.getComponent('minecraft:health')?.currentValue);
        if (item) row.push(stack(item));
        else if (health !== undefined) row.push(round(health));
        const box = holds ? attempt(() => entity.getComponent('minecraft:inventory')?.container) : undefined;
        if (box) {
          const slots = [];
          for (let i = 0; i < box.size; i++) slots.push(stack(box.getItem(i)));
          while (slots.length && slots.at(-1) === '') slots.pop();
          row.push(slots);
        }
        seen[`${short(entity.typeId)}#${this.number(entity.id)}`] = row;
      }
      for (const key of this.seen ?? []) if (!(key in seen)) this.change(key, null);
      for (const [key, row] of Object.entries(seen)) this.change(key, row);
      this.seen = Object.keys(seen);
    }
    this.scenario.each?.(this, this.t);
  }
  // Entity ids differ from run to run: number them in the order the cell saw them.
  number(entity) {
    this.ids ??= new Map();
    if (!this.ids.has(entity)) this.ids.set(entity, this.ids.size);
    return this.ids.get(entity);
  }
}

const names = Object.keys(scenarios);
const { spacing = 16, columns = 8, y = -60, settle = 20, first = [8, 8], areas, rules = [] } = options;
// A group with `restart` runs on in a second session of the same world, which reads from its first tick.
const resume = shared.session === 2;
const place = (index) => ({ x: first[0] + (index % columns) * spacing, y, z: first[1] + Math.floor(index / columns) * spacing });

function* session() {
  const overworld = world.getDimension('overworld');
  const run = (command) => attempt(() => overworld.runCommand(command));
  const quiet = ['domobspawning false', 'randomtickspeed 0', 'dodaylightcycle false', 'doweathercycle false',
    'sendcommandfeedback false', 'commandblockoutput false', 'mobgriefing true'];
  // Players of the group first: chunks around them load by themselves.
  const players = resume && !options.back ? [] : options.players ?? [];
  for (let waited = 0; world.getAllPlayers().length < players.length; waited++) {
    if (waited > 1200) throw new Error('the players never joined');
    yield;
  }
  if (players.length) for (let i = 0; i < 60; i++) yield;
  if (!resume) players.forEach((name, i) => run(`tp ${name} ${(options.stand?.[name] ?? options.stand?.[i] ?? [0.5, -60, 0.5]).join(' ')}`));
  if (!resume) {
    for (const rule of [...quiet, ...rules]) run(`gamerule ${rule}`);
    run(`time set ${options.time ?? 'noon'}`);
    const spots = names.map((_, i) => place(i));
    const whole = [Math.min(...spots.map((p) => p.x)) - 16, Math.min(...spots.map((p) => p.z)) - 16,
      Math.max(...spots.map((p) => p.x)) + 16, Math.max(...spots.map((p) => p.z)) + 16];
    // A ticking area holds at most 100 chunks.
    const pieces = [];
    for (const [x0, z0, x1, z1] of areas ?? (players.length ? [] : [whole]))
      for (let x = x0; x <= x1; x += 160 - (((x % 16) + 16) % 16))
        for (let z = z0; z <= z1; z += 160 - (((z % 16) + 16) % 16))
          pieces.push([x, z, Math.min(x1, x - (((x % 16) + 16) % 16) + 159), Math.min(z1, z - (((z % 16) + 16) % 16) + 159)]);
    if (pieces.length > 10) throw new Error('more than ten ticking areas');
    pieces.forEach(([x0, z0, x1, z1], i) => run(`tickingarea add ${x0} 0 ${z0} ${x1} 0 ${z1} tech${i} true`));
  }
  const cells = names.map((name, i) => {
    const scenario = scenarios[name];
    const at = scenario.origin ? { x: scenario.origin[0], y: scenario.origin[1], z: scenario.origin[2] } : place(i);
    return new Cell(name, scenario, at, world.getDimension(scenario.dimension ?? 'overworld'));
  });
  for (let waited = 0; ; waited++) {
    if (cells.every((cell) => resume || cell.scenario.unloaded || attempt(() => cell.block([0, 0, 0])))) break;
    if (waited > 400) throw new Error('the cells never loaded');
    yield;
  }
  // The chunks around a player come one after the other: a cell's edges later than its middle.
  if (players.length) for (let i = 0; i < 60; i++) yield;
  print({ loaded: system.currentTick });
  for (const cell of cells) {
    cell.t = 'build';
    if (!resume) cell.scenario.build?.(cell);
  }
  for (let i = 0; i < (resume ? 0 : settle); i++) yield;
  // Redstone works every other tick: all scenarios start on the same phase of the server's clock.
  while (!resume && system.currentTick % 2 !== 0) yield;
  const start = system.currentTick;
  const flush = (cell) => {
    if (cell.rows.length || cell.errors.length) print({ key: cell.name, start, rows: cell.rows, errors: cell.errors });
    cell.rows = [];
    cell.errors = [];
  };
  const length = Math.max(...cells.map(({ scenario }) => (scenario.shift ?? 0) + (scenario.ticks ?? 40)));
  for (let t = 0; t < length; t++) {
    for (const cell of cells) {
      const from = cell.scenario.shift ?? 0;
      if (t < from || t - from >= (cell.scenario.ticks ?? 40)) continue;
      cell.t = t - from;
      try {
        if (!resume) cell.scenario.at?.[cell.t]?.(cell);
        cell.read();
      } catch (error) {
        cell.errors.push(`t=${cell.t} ${error} ${error.stack ?? ''}`);
      }
      // Whatever the server's stop cuts off is printed by then.
      if (shared.session) flush(cell);
    }
    if (shared.session === 1) print({ tick: t, stop: t === options.stop });
    // Scenarios that know when they are done need not fill their time.
    if (cells.every(({ scenario }, i) => scenario.over?.(cells[i]))) break;
    yield;
  }
  cells.forEach(flush);
  print({ done: names.length, ticks: system.currentTick - start });
}

let work;
const step = () => {
  try {
    work ??= session();
    if (work.next().done) return system.clearRun(timer);
  } catch (error) {
    print({ failed: `${error} ${error.stack ?? ''}` });
    system.clearRun(timer);
  }
};
const timer = system.runInterval(step, 1);
