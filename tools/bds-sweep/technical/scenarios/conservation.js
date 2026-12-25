// The random action lists of `security/item-conservation` on BDS (docs/research/item-conservation-audit.md, "The same steps
// on BDS"): three players do what a `.steps` file says, and everything the room holds is counted in the units of
// `conservation/census.rs`. What the list's own commands bring in or take away is counted around each of them, so what is
// left over at the end was doubled or lost by play.
import { BlockVolume, world } from '@minecraft/server';
import { shared } from './shared.js';

const { players: NAMES, steps: STEPS, recipes: RECIPES } = shared;
const LAST = STEPS.at(-1)[0];
export const options = { players: NAMES, stand: NAMES.map((_, i) => [6.5 + i, -60, 24.5]), settle: 60, first: [0, 0], y: 0 };
const WORTH = {
  oak_log: ['wood', 8], charcoal: ['wood', 8], oak_planks: ['wood', 2], stick: ['wood', 1], crafting_table: ['wood', 8], chest: ['wood', 16],
  gold_block: ['gold', 81], gold_ingot: ['gold', 9], raw_gold: ['gold', 9], gold_nugget: ['gold', 1],
  bucket: ['bucket', 1], water_bucket: ['bucket', 1], milk_bucket: ['bucket', 1], axolotl_bucket: ['bucket', 1],
  potion: ['bottle', 1], glass_bottle: ['bottle', 1], honey_bottle: ['bottle', 1], emerald: ['emerald', 1], potato: ['potato', 1],
  baked_potato: ['potato', 1], sand: ['sand', 1], glass: ['sand', 1], bread: ['bread', 1], saddle: ['saddle', 1], lead: ['lead', 1],
  music_disc_cat: ['disc', 1], writable_book: ['book', 1], frame: ['frame', 1], dandelion: ['flower', 1],
  undyed_shulker_box: ['shulker box', 1], diamond_sword: ['sword', 1], lapis_lazuli: ['lapis', 1],
};
const CONTAINERS = ['chest', 'barrel', 'undyed_shulker_box', 'furnace', 'lit_furnace', 'hopper', 'dropper', 'dispenser'];
const BLOCKS = Object.keys(WORTH).filter((name) => ['oak_log', 'oak_planks', 'crafting_table', 'chest', 'gold_block', 'sand', 'frame', 'undyed_shulker_box'].includes(name));
// What holds an item no script can read: broken at the end.
const HOLDERS = ['frame', 'glow_frame', 'jukebox', 'lectern', 'flower_pot', 'soul_campfire', 'campfire'];
const short = (name) => name.replace(/^minecraft:/, '');
const attempt = (read) => {
  try {
    return read();
  } catch (error) {
    return undefined;
  }
};
const FROM = { x: 0, y: 63, z: 0 };
const TO = { x: 15, y: 80, z: 15 };
const found = (c, names) => attempt(() => [...c.dimension.getBlocks(new BlockVolume(FROM, TO), { includeTypes: names.map((name) => `minecraft:${name}`) }, true).getBlockLocationIterator()]) ?? [];
const count = (c) => {
  const all = {};
  const add = (name, n) => {
    const worth = WORTH[short(name)];
    if (worth) all[worth[0]] = (all[worth[0]] ?? 0) + worth[1] * n;
  };
  const stack = (item) => {
    if (!item) return;
    add(item.typeId, item.amount);
    box(attempt(() => item.getComponent('minecraft:inventory')?.container));
  };
  const box = (container) => {
    for (let i = 0; container && i < container.size; i++) stack(container.getItem(i));
  };
  const worn = (one) => ['Mainhand', 'Offhand', 'Head', 'Chest', 'Legs', 'Feet', 'Body'].forEach((slot) => {
    if (slot === 'Mainhand' && one.typeId === 'minecraft:player') return;
    stack(attempt(() => one.getComponent('minecraft:equippable')?.getEquipment(slot)));
  });
  for (const player of world.getAllPlayers()) {
    box(attempt(() => player.getComponent('minecraft:inventory')?.container));
    box(attempt(() => player.getComponent('minecraft:ender_inventory')?.container));
    stack(attempt(() => player.getComponent('minecraft:cursor_inventory')?.item));
    worn(player);
  }
  for (const one of c.dimension.getEntities({ excludeTypes: ['minecraft:player'] })) {
    if (one.typeId === 'minecraft:item') stack(attempt(() => one.getComponent('minecraft:item').itemStack));
    else if (one.typeId === 'minecraft:falling_block') add('sand', 1);
    else {
      box(attempt(() => one.getComponent('minecraft:inventory')?.container));
      worn(one);
    }
  }
  for (const place of found(c, CONTAINERS)) box(attempt(() => c.dimension.getBlock(place).getComponent('minecraft:inventory')?.container));
  for (const name of BLOCKS) add(name, found(c, [name]).length);
  return all;
};
const less = (a, b) => Object.fromEntries([...new Set([...Object.keys(a), ...Object.keys(b)])].sort().map((kind) => [kind, (a[kind] ?? 0) - (b[kind] ?? 0)]).filter(([, n]) => n));
const plus = (a, b) => less(a, Object.fromEntries(Object.entries(b).map(([kind, n]) => [kind, -n])));

// The words of a slot, in the client's vocabulary (crates/bds-sweep/src/requests.rs).
const SLOTS = { inv: 'combined', hotbar: 'hotbar', inventory: 'inventory', cursor: 'cursor', armor: 'armor', offhand: 'offhand', grid: 'grid', chest: 'level', barrel: 'barrel', shulker: 'shulker', 'furnace-input': 'furnace', 'furnace-fuel': 'furnace-fuel', 'furnace-output': 'furnace-result', anvil: 'anvil', 'anvil-more': 'anvil-material', grindstone: 'grindstone', 'grindstone-more': 'grindstone-more', enchanting: 'enchanting', lapis: 'lapis', created: 'created' };
// What a request names, looked up in what the player has: like `Sheet` in conservation/requests.rs.
class Sheet {
  constructor(c, name) {
    const box = attempt(() => c.player(name).getComponent('minecraft:inventory').container);
    this.main = [...Array(36)].map((_, i) => box?.getItem(i)).map((item) => ({ item: item?.typeId, n: item?.amount ?? 0 }));
    const window = attempt(() => (c.windows[name].entity?.isValid ? c.windows[name].entity : c.dimension.getBlock(c.windows[name].place)).getComponent('minecraft:inventory').container);
    this.window = [...Array(window?.size ?? 0)].map((_, i) => window.getItem(i)).map((item) => ({ item: item?.typeId, n: item?.amount ?? 0 }));
    this.other = {};
  }
  find(word, amount) {
    const [plain, made] = word.split('!');
    const named = (slot, text) => ({ slot, text: made ? `${text}@${made}` : slot.changed && slot.n ? `${text}@self` : text });
    if (plain === 'free' || plain.startsWith('first:')) {
      const item = plain.slice(6);
      const i = this.main.findIndex((slot) => (plain === 'free' ? !slot.n : slot.item === item && slot.n >= Math.max(amount, 1)));
      return i < 0 ? undefined : named(this.main[i], `combined:${i}`);
    }
    const [container, number] = plain.split(':');
    if (!SLOTS[container]) return undefined;
    if (container === 'created') return { slot: { n: 64 }, text: `created:${number}@self` };
    const own = ['inv', 'hotbar', 'inventory'].includes(container) ? this.main[number] : ['chest', 'barrel', 'shulker', 'furnace-input', 'furnace-fuel', 'furnace-output'].includes(container) ? this.window[number] : undefined;
    return named(own ?? (this.other[plain] ??= { n: 0 }), `${SLOTS[container]}:${number}`);
  }
  move(from, to, n) {
    from.slot.n -= Math.min(n, from.slot.n);
    from.slot.changed = true;
    if (to) Object.assign(to.slot, { item: to.slot.n ? to.slot.item : from.slot.item, n: to.slot.n + n, changed: true });
  }
}
const request = (c, name, text) => {
  const sheet = new Sheet(c, name);
  const out = [];
  for (const part of text.split(' ; ')) {
    const [how, ...rest] = part.split(' ');
    const much = (word, from) => (word === 'all' ? sheet.find(from, 1)?.slot.n || 1 : Number(word));
    // BDS ends the connection of who asks for none or for more than 64: the rest of the list would be played by nobody.
    if (rest[0] !== 'all' && ['take', 'place', 'drop', 'consume'].includes(how) && !(Number(rest[0]) >= 1 && Number(rest[0]) <= 64)) return false;
    if (how === 'take' || how === 'place') {
      const n = much(rest[0], rest[1]);
      const [from, to] = [sheet.find(rest[1], n), sheet.find(rest[2], 0)];
      if (!from || !to) return false;
      out.push(`${how} ${n} ${from.text} ${to.text}`);
      sheet.move(from, to, n);
    } else if (how === 'swap') {
      const [a, b] = [sheet.find(rest[0], 1), sheet.find(rest[1], 0)];
      if (!a || !b) return false;
      // BDS swaps two stacks only (scenarios/crafts.js): into an empty slot a client takes the whole stack.
      out.push(b.slot.n || !a.slot.n ? `swap ${a.text} ${b.text}` : `take ${a.slot.n} ${a.text} ${b.text}`);
      [a.slot.item, a.slot.n, b.slot.item, b.slot.n] = [b.slot.item, b.slot.n, a.slot.item, a.slot.n];
      a.slot.changed = b.slot.changed = true;
    } else if (how === 'drop' || how === 'consume') {
      const n = much(rest[0], rest[1]);
      const from = sheet.find(rest[1], n);
      if (!from) return false;
      out.push(`${how} ${n} ${from.text}`);
      sheet.move(from, undefined, n);
    } else if (how === 'craft' && RECIPES[rest[0]]) out.push(`craft ${RECIPES[rest[0]]} ${rest[1]}`);
    else if (how === 'offer') out.push(`craft enchant:${rest[0]} 1`);
    else if (how === 'rename') out.push(part);
    else if (how === 'grind') out.push(`grind ${sheet.find(rest[0], 1).text}`);
    else return false;
  }
  c.order(name, `request ${out.join(' ; ')} ;`);
  return true;
};
const named = (c, name) => c.dimension.getEntities({ name })[0];
// Every action a player can be told; false if what it names is not there, as the list wants it left out.
const ACTIONS = {
  run: (c, who, rest) => (c.order(who, `command ${rest}`), true),
  select: (c, who, rest) => (c.order(who, `select ${rest}`), true),
  open: (c, who) => ((c.windows[who] = {}), c.order(who, 'open-inventory'), true),
  close: (c, who) => ((c.windows[who] = {}), c.order(who, 'close-inventory'), true),
  click(c, who, rest) {
    const [x, y, z] = rest.split(' ').map(Number);
    c.windows[who] = { place: { x, y, z } };
    c.order(who, `use-on ${rest}`);
    return true;
  },
  hit: (c, who, rest) => (c.order(who, `action start ${rest} 1`), c.order(who, `action abort ${rest} 1`), true),
  break(c, who, rest) {
    const [x, y, z] = rest.split(' ').map(Number);
    if (c.dimension.getBlock({ x, y, z })?.isAir) return false;
    c.order(who, `mine ${rest} 1 10`);
    return true;
  },
  'use-on'(c, who, rest) {
    const one = named(c, rest);
    if (one) c.order(who, `interact-named ${one.id}`), (c.windows[who] = { entity: one });
    return !!one;
  },
  attack(c, who, rest) {
    const one = named(c, rest);
    if (one) c.order(who, `attack-named ${one.id}`);
    return !!one;
  },
  use: (c, who) => (c.order(who, 'use'), true),
  'finish-use': (c, who) => (c.order(who, 'consume'), true),
  'let-go': (c, who) => (c.order(who, 'release-item'), true),
  // The client comes back by itself.
  respawn: () => false,
  leave: (c, who) => (c.order(who, 'quit'), (c.away[who] = Infinity), true),
  join: (c, who) => (c.ask('join', who, NAMES.indexOf(who)), (c.away[who] = c.t + 300), true),
  request,
  // The stacks they name are those the client was sent whole: asked for a little before (`each`).
  'swap-old': (c, who, rest) => (c.order(who, `old-swap ${rest}`), true),
  'claim-old': (c, who, rest) => (c.order(who, `old-claim ${rest}`), true),
};
export const scenarios = {
  [`seed ${shared.seed}`]: {
    ticks: LAST + 200,
    unloaded: true,
    build(c) {
      c.windows = Object.fromEntries(NAMES.map((name) => [name, {}]));
      c.next = 0;
      // Until when each is expected to be gone, and since when it is missing.
      c.away = {};
      c.missing = {};
      c.credit = {};
      c.done = {};
      NAMES.forEach((name) => (c.ask('console', `op ${name}`), c.run(`gamemode survival ${name}`, false)));
    },
    each(c, t) {
      for (; c.next < STEPS.length && STEPS[c.next][0] <= t; c.next++) {
        const [, who, action] = STEPS[c.next];
        const [word, ...words] = action.split(' ');
        const rest = words.join(' ');
        if (who === 'server') {
          if (!action.startsWith('/')) continue;
          const before = count(c);
          attempt(() => c.dimension.runCommand(action.slice(1)));
          c.credit = plus(c.credit, less(count(c), before));
          continue;
        }
        const tally = (c.done[word] ??= [0, 0]);
        tally[0] += 1;
        if (attempt(() => c.player(who)) || word === 'join') tally[1] += Number(!!ACTIONS[word]?.(c, who, rest));
      }
      // A request names stacks by the ids the client was told last, an old swap by the stacks it was sent whole.
      for (const [at, who, action] of STEPS.slice(c.next, c.next + 60)) if (at === t + 3 && /^(request|(swap|claim)-old)/.test(action) && attempt(() => c.player(who))) c.order(who, 'resync');
      if (t % 100 === 20 && t < LAST) NAMES.forEach((name) => c.run(`effect ${name} haste 10 255 true`, false));
      for (const name of NAMES) {
        if (attempt(() => c.player(name))) c.missing[name] = undefined;
        else if (!(c.away[name] > t)) {
          c.missing[name] ??= t;
          // Its session has to be gone first (about ten seconds).
          if (t - c.missing[name] === 220 && t < LAST) (c.note('was thrown out', [name, c.missing[name]]), ACTIONS.join(c, name));
        }
      }
      if (t % 40 === 0) c.note('left over', less(count(c), c.credit));
      if (t === LAST + 20) NAMES.filter((name) => attempt(() => c.player(name))).forEach((name) => c.order(name, 'close-inventory'));
      // The last whole send of the slots a script cannot read (technical_wire.py left).
      if (t === LAST + 34) NAMES.filter((name) => attempt(() => c.player(name))).forEach((name) => c.order(name, 'resync'));
      if (t === LAST + 40) {
        c.note('left over before the holders are broken', less(count(c), c.credit));
        found(c, HOLDERS).forEach(({ x, y, z }) => c.run(`setblock ${x} ${y} ${z} air destroy`, false));
        c.dimension.getEntities({ excludeTypes: ['minecraft:player', 'minecraft:item'] }).forEach((one) => one.kill());
      }
      if (t === LAST + 100) {
        const all = count(c);
        c.note('put in', c.credit);
        c.note('there', all);
        c.note('left over at the end', less(all, c.credit));
        c.note('steps, and those that found what they name', c.done);
      }
    },
  },
};
