// One arena: a walled box of its own, what a scenario may do in it, and what is recorded about it.
// Only Mojang's public script API and commands. Positions are relative to the arena's floor corner:
// [0, 0, 0] is the first block of air over the floor.
import { BlockPermutation, EnchantmentType, EquipmentSlot, ItemStack, world } from '@minecraft/server';
import { spawnSimulatedPlayer } from '@minecraft/server-gametest';
import { place } from './origin.js';

export const full = (name) => (name.includes(':') ? name : `minecraft:${name}`);
export const short = (name) => name.replace(/^minecraft:/, '');
export const round = (n) => Math.round(n * 1e4) / 1e4;
export const attempt = (read) => {
  try {
    return read();
  } catch {
    return undefined;
  }
};
const stack = (item) => (item ? `${short(item.typeId)}*${item.amount}` : null);
const EMPTY = 'null';
const WORN = { Mainhand: 'slot.weapon.mainhand', Offhand: 'slot.weapon.offhand', Head: 'slot.armor.head', Chest: 'slot.armor.chest', Legs: 'slot.armor.legs', Feet: 'slot.armor.feet' };
export const SIZE = [16, 8, 16];

export class Arena {
  constructor(name, scenario, origin, serial) {
    Object.assign(this, { name, scenario, origin, serial, t: 0, rows: [], events: [], notes: [], errors: [] });
    this.dimension = world.getDimension(scenario.dimension ?? 'overworld');
    this.size = scenario.size ?? SIZE;
    this.labels = new Map();
    this.kinds = {};
    this.last = new Map();
    this.effects = new Map();
    this.players = [];
    this.waiters = [];
    this.present = new Set();
  }

  // ---- places
  at([x, y, z]) {
    return { x: this.origin.x + x, y: this.origin.y + y, z: this.origin.z + z };
  }
  // The middle of a block's floor, where /summon puts a mob.
  middle([x, y, z]) {
    return this.at([x + 0.5, y, z + 0.5]);
  }
  text(offset) {
    const { x, y, z } = this.at(offset);
    return `${x} ${y} ${z}`;
  }
  local({ x, y, z }) {
    return [round(x - this.origin.x), round(y - this.origin.y), round(z - this.origin.z)];
  }
  // Two blocks beyond the walls still belong to the arena.
  holds({ x, y, z }) {
    const [lx, ly, lz] = this.local({ x, y, z });
    return lx >= -3 && lz >= -3 && lx < this.size[0] + 3 && lz < this.size[2] + 3 && ly >= -4 && ly < this.size[1] + 24;
  }

  // ---- what a scenario does
  // Resolves after the readings of the tick `n` ticks from now.
  wait(n = 1) {
    return new Promise((resolve) => this.waiters.push([this.t + n, resolve]));
  }
  async until(condition, limit = 200) {
    for (let i = 0; i < limit; i++) {
      if (condition()) return true;
      await this.wait(1);
    }
    return false;
  }
  note(what, value = null) {
    this.notes.push([this.t, what, value]);
  }
  check(condition, message) {
    if (!condition) this.errors.push(`t=${this.t} ${message}`);
  }
  // A command that does nothing spoils the scenario loudly.
  run(command, needed = true) {
    try {
      const { successCount } = this.dimension.runCommand(command);
      if (needed && !successCount) this.errors.push(`t=${this.t} no effect: ${command}`);
      return successCount;
    } catch (error) {
      this.errors.push(`t=${this.t} ${command}: ${error}`);
      return 0;
    }
  }
  set(offset, name, states) {
    this.dimension.setBlockPermutation(this.at(offset), BlockPermutation.resolve(full(name), states));
  }
  fill(low, high, name) {
    this.run(`fill ${this.text(low)} ${this.text(high)} ${name}`, false);
    for (const corner of [low, high]) this.check(short(this.block(corner)?.typeId ?? 'unloaded') === short(name), `fill of ${name} at ${corner}`);
  }
  block(offset) {
    return this.dimension.getBlock(this.at(offset));
  }
  item(name, amount = 1, enchantments = {}) {
    const item = new ItemStack(full(name), amount);
    const list = Object.entries(enchantments).map(([type, level]) => ({ type: new EnchantmentType(type), level }));
    if (list.length) item.getComponent('minecraft:enchantable').addEnchantments(list);
    return item;
  }
  // `options`: `label`, and those of the API (`spawnEvent`, `initialRotation`, `initialPersistence`). Mobs are
  // persistent unless told otherwise: far from every player BDS takes the others away within a tick.
  spawn(name, offset, { label, ...options } = {}) {
    const entity = this.dimension.spawnEntity(full(name), this.middle(offset), { initialPersistence: true, ...options });
    this.label(entity, label);
    return entity;
  }
  // As `spawn`, again until it is no baby (what a mob is born as is drawn).
  async grown(name, offset, options = {}) {
    for (let i = 0; i < 40; i++) {
      const entity = this.dimension.spawnEntity(full(name), this.middle(offset), { initialPersistence: true });
      if (!entity.hasComponent('minecraft:is_baby')) {
        this.label(entity, options.label);
        return entity;
      }
      entity.remove();
    }
    throw new Error(`no grown ${name} in 40`);
  }
  player(offset, { label = 'player', mode = 'Survival', look } = {}) {
    const player = spawnSimulatedPlayer({ ...this.middle(offset), dimension: this.dimension }, `${label}_${this.serial}`, mode);
    // The API puts it on the corner of the block.
    player.teleport(this.middle(offset));
    this.players.push(player);
    this.label(player, label);
    if (look) player.lookAtLocation(this.middle(look));
    return player;
  }
  wear(entity, slot, item) {
    const worn = entity.getComponent('minecraft:equippable');
    if (worn) worn.setEquipment(EquipmentSlot[slot], typeof item === 'string' ? this.item(item) : item);
    // Mobs have no such component: the command dresses them, with a plain item.
    else if (typeof item !== 'string') throw new Error(`a ${short(entity.typeId)} wears plain items only`);
    else entity.runCommand(`replaceitem entity @s ${WORN[slot]} 0 ${item}`);
  }
  // Puts an item into the hand (hotbar slot 0 unless named).
  hold(player, item, slot = 0) {
    player.setItem(typeof item === 'string' ? this.item(item) : item, slot, true);
  }
  // With `--observer`: brings the recording client here, where no mob minds it. It is one for all arenas, so
  // play the one it should see alone (`--only`).
  observer(offset) {
    const [client] = world.getPlayers({ name: 'Observer' });
    if (!client) return;
    client.setGameMode('Spectator');
    client.teleport(this.middle(offset));
  }
  // A line in the observer's capture, so that a packet's place between two is known.
  mark(label) {
    this.note('mark', label);
    if (world.getPlayers({ name: 'Observer' }).length)
      this.run(`tellraw Observer ${JSON.stringify({ rawtext: [{ text: `bds-sweep:mark ${label} ;` }] })}`);
  }
  carried(player) {
    const box = player.getComponent('minecraft:inventory').container;
    const held = {};
    for (let i = 0; i < box.size; i++) if (box.getItem(i)) held[i] = stack(box.getItem(i));
    return held;
  }

  // ---- what is recorded
  label(entity, wanted) {
    if (this.labels.has(entity.id)) return this.labels.get(entity.id);
    const base = wanted ?? short(entity.typeId);
    const n = (this.kinds[base] = (this.kinds[base] ?? 0) + 1);
    const label = n === 1 && wanted ? base : `${base}#${n}`;
    this.labels.set(entity.id, label);
    this.rows.push([this.t, label, 'type', short(entity.typeId)]);
    return label;
  }
  change(label, field, value) {
    const key = `${label} ${field}`;
    const text = JSON.stringify(value ?? null);
    if ((this.last.get(key) ?? EMPTY) === text) return;
    this.last.set(key, text);
    this.rows.push([this.t, label, field, value ?? null]);
  }
  read() {
    const seen = new Set();
    const [x, y, z] = this.size;
    const inside = this.dimension.getEntities({ location: this.at([-3, -4, -3]), volume: { x: x + 5, y: y + 27, z: z + 5 } });
    for (const entity of inside) {
      if (!entity.isValid) continue;
      const label = this.label(entity);
      seen.add(label);
      if (!this.present.has(label)) this.change(label, 'here', true);
      this.change(label, 'pos', this.local(entity.location));
      const v = entity.getVelocity();
      this.change(label, 'vel', [round(v.x), round(v.y), round(v.z)]);
      const turn = attempt(() => entity.getRotation());
      if (turn) this.change(label, 'rot', [round(turn.x), round(turn.y)]);
      const health = attempt(() => entity.getComponent('minecraft:health')?.currentValue);
      if (health !== undefined) this.change(label, 'hp', round(health));
      this.change(label, 'is', ['isOnGround', 'isInWater', 'isFalling', 'isSneaking', 'isSprinting', 'isSwimming', 'isClimbing', 'isJumping', 'isGliding', 'isFlying']
        .filter((flag) => attempt(() => entity[flag])).map((flag) => flag.slice(2).toLowerCase()).join(' ') || null);
      this.change(label, 'fire', attempt(() => entity.getComponent('minecraft:onfire')?.onFireTicksRemaining));
      const target = attempt(() => entity.target);
      this.change(label, 'target', target && this.label(target));
      const under = attempt(() => entity.getComponent('minecraft:riding')?.entityRidingOn);
      this.change(label, 'rides', under && this.label(under));
      this.readEffects(entity, label);
      const item = attempt(() => entity.getComponent('minecraft:item')?.itemStack);
      if (item) this.change(label, 'item', stack(item));
    }
    for (const label of this.present) if (!seen.has(label)) this.change(label, 'here', false);
    this.present = seen;
    const { blocks } = this.scenario;
    if (blocks) this.readBlocks(...blocks);
    this.scenario.each?.(this);
  }
  // [amplifier, ticks left], again only when the time left is not one tick less than before.
  readEffects(entity, label) {
    const before = this.effects.get(label) ?? {};
    const now = {};
    for (const effect of attempt(() => entity.getEffects()) ?? []) now[short(effect.typeId)] = [effect.amplifier, effect.duration];
    for (const [name, [amplifier, left]] of Object.entries(now)) {
      const was = before[name];
      if (!was || was[0] !== amplifier || was[1] - 1 !== left) this.rows.push([this.t, label, `effect ${name}`, [amplifier, left]]);
    }
    for (const name of Object.keys(before)) if (!now[name]) this.rows.push([this.t, label, `effect ${name}`, null]);
    this.effects.set(label, now);
  }
  readBlocks(low, high) {
    for (let x = low[0]; x <= high[0]; x++)
      for (let y = low[1]; y <= high[1]; y++)
        for (let z = low[2]; z <= high[2]; z++) {
          const block = attempt(() => this.block([x, y, z]));
          const states = block ? Object.entries(block.permutation.getAllStates()).map(([k, v]) => `${short(k)}=${v}`).join(',') : '';
          this.change('blocks', `${x} ${y} ${z}`, block ? short(block.typeId) + (states && `[${states}]`) : 'unloaded');
        }
  }

  // ---- before and after
  // The walls keep mobs in and the next arena's out; `walls: false` leaves the plain field.
  build() {
    const [x, y, z] = this.size;
    if (!place(this.scenario.dimension).flat) {
      // Room in the terrain, on a stone floor. A layer at a time: /fill takes 32768 blocks at most.
      this.fill([-1, -1, -1], [x, -1, z], 'stone');
      for (let layer = 0; layer <= y; layer++) this.fill([-1, layer, -1], [x, layer, z], 'air');
      // Against lava and what else hangs over it.
      if (this.scenario.walls !== false) this.fill([-1, y + 1, -1], [x, y + 1, z], 'barrier');
    }
    if (this.scenario.walls !== false)
      for (const [low, high] of [[[-1, 0, -1], [x, y, -1]], [[-1, 0, z], [x, y, z]], [[-1, 0, 0], [-1, y, z - 1]], [[x, 0, 0], [x, y, z - 1]]])
        this.fill(low, high, 'barrier');
    this.scenario.build?.(this);
  }
  clear() {
    for (const player of this.players) attempt(() => player.disconnect());
    for (const entity of this.dimension.getEntities({ location: this.at([-3, -4, -3]), volume: { x: this.size[0] + 5, y: this.size[1] + 27, z: this.size[2] + 5 } }))
      attempt(() => entity.remove());
  }
}
