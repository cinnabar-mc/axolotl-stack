// Armor stands and cushions (M11): eight players side by side, each at a stand of its own two blocks east of it. A click names the point of the actor it lands on
// (`claim-hit`) apart from where the player looks, so that it shows which of the two BDS goes by.
//   take     an empty hand at a stand that wears and holds everything: which piece comes for which height, by the click's point and by the look
//   give     each kind of item clicked onto a bare and onto a full stand
//   hits     two hits 1 to 12 ticks apart, a creative hit, an arrow, a hit by a mob, by an explosion, fire and lava
//   place    a stand set down from 24 directions, on a slab, a carpet, beside a wall, under a ceiling, where somebody stands, by a dispenser
//   pose     sneaking clicks, and redstone of 0 to 15 at its feet
//   cushion  each colour laid on, beside and under a block; from eight directions; sat on; its block taken away; every way to break it
import { shared } from './shared.js';

const PLAYERS = Array.from({ length: 8 }, (_, n) => `Stand${n}`);
const MODE = shared.mode;
const plot = (n) => [8, -60, 8 + 16 * n];
export const options = {
  players: PLAYERS, stand: PLAYERS.map((_, n) => { const [x, y, z] = plot(n); return [x - 1.5, y, z + 0.5, -90, 0]; }), settle: 60, areas: [[-24, 0, 55, 143]], rules: ['naturalregeneration false'],
};
export const scenarios = {};
const clocks = PLAYERS.map(() => 0);
const round = (value) => Math.round(value * 1000) / 1000;
const off = (c, { x, y, z }) => [round(x - c.origin.x), round(y - c.origin.y), round(z - c.origin.z)];
const SLOTS = ['Head', 'Chest', 'Legs', 'Feet', 'Mainhand', 'Offhand'];
const worn = (e) => SLOTS.map((slot) => { const item = e.getComponent('minecraft:equippable')?.getEquipment(slot); return item ? `${item.typeId.slice(10)}*${item.amount}` : ''; });
const all = (c, kinds = ['minecraft:armor_stand', 'minecraft:cushion', 'minecraft:item']) => c.entities([[-6, -4, -7], [12, 8, 7]]).filter((e) => kinds.includes(e.typeId));
const watch = (c) => {
  c.change('there', all(c).map((e) => [e.typeId.slice(10), ...off(c, e.location), round(e.getRotation().y), ...(e.typeId === 'minecraft:item' ? [c.stackOf(e)] : [])]));
  if (c.stand?.isValid) c.change('stand', worn(c.stand));
  c.change('player', c.carried(c.who));
};
const START = 30;
const say = (c, label) => c.mark(`@${c.who} ${label}`);
const scene = (name, ticks, { at = {}, build, stand = true, each = watch, game = 'survival' } = {}) => {
  const n = clocks.reduce((best, clock, other) => (clock < clocks[best] ? other : best), 0);
  const who = PLAYERS[n];
  const acts = {
    0(c) {
      c.who = who;
      for (const e of c.entities([[-6, -4, -7], [12, 8, 7]])) if (e.typeId !== 'minecraft:player') e.remove();
      c.fill([-5, 0, -6], [11, 7, 6], 'air').fill([-5, -1, -6], [11, -1, 6], 'grass_block');
      c.run(`gamemode ${game} ${who}`, false);
      c.run(`clear ${who}`, false);
      c.run(`effect ${who} instant_health 1 20 true`, false);
      c.run(`tp ${who} ${c.origin.x - 1.5} ${c.origin.y}.0 ${c.origin.z + 0.5} -90 0`);
      for (const line of ['select 0', 'sneak off', 'claim-hit 0 0 0', 'look -90 0']) c.order(who, line);
    },
    4: (c) => build?.(c),
    8(c) {
      if (!stand) return;
      c.run(`summon armor_stand ${c.origin.x + 0.5} ${c.origin.y}.0 ${c.origin.z + 0.5} 90 0`);
      [c.stand] = all(c, ['minecraft:armor_stand']);
    },
  };
  for (const [t, act] of Object.entries(at)) acts[START + Number(t)] = act;
  scenarios[name] = { origin: plot(n), unloaded: true, shift: clocks[n], ticks: START + ticks, at: acts, each: (c, t) => t >= START - 3 && each(c, t) };
  clocks[n] += START + ticks + 2;
};
const hand = (c, item, amount = 1) => c.run(`replaceitem entity ${c.who} slot.hotbar 0 ${item} ${amount}`);
const dress = (c) => {
  const at = `@e[type=armor_stand,x=${c.origin.x},y=${c.origin.y},z=${c.origin.z},r=3]`;
  for (const [slot, item] of [['armor.head', 'iron_helmet'], ['armor.chest', 'iron_chestplate'], ['armor.legs', 'iron_leggings'], ['armor.feet', 'iron_boots'], ['weapon.mainhand', 'iron_sword'], ['weapon.offhand', 'shield']])
    c.run(`replaceitem entity ${at} slot.${slot} 0 ${item}`, false);
};
const click = (c) => c.order(c.who, `interact-named ${c.stand.id}`);
const hit = (c) => c.order(c.who, `attack-named ${c.stand.id}`);
// The pitch from the eyes, 1.62 up, to a height of the stand two blocks on.
const pitch = (height) => round((Math.atan2(1.62 - height, 2) * 180) / Math.PI);

if (MODE === 'take') {
  for (let height = 0.05; height < 2.1; height += 0.1) {
    const h = round(height);
    scene(`the click names ${h}, the look is level`, 14, { at: { '-18': dress, 0: (c) => (say(c, 'click'), c.order(c.who, `claim-hit 0 ${h} 0`)), 2: click } });
    scene(`the look is at ${h}, the click names the feet`, 14, { at: { '-18': dress, 0: (c) => (say(c, 'click'), c.order(c.who, `look -90 ${pitch(h)}`)), 4: click } });
  }
  // Only some of it is there: does the click fall to what is left?
  for (const [name, gear] of Object.entries({ 'only boots': ['armor.feet iron_boots'], 'only a helmet': ['armor.head iron_helmet'], 'only a sword': ['weapon.mainhand iron_sword'], 'only a shield': ['weapon.offhand shield'], nothing: [] }))
    for (const h of [0.3, 0.8, 1.2, 1.8])
      scene(`${name}, the click names ${h}`, 14, {
        at: { '-18': (c) => gear.forEach((one) => { const [slot, item] = one.split(' '); c.run(`replaceitem entity @e[type=armor_stand,x=${c.origin.x},y=${c.origin.y},z=${c.origin.z},r=3] slot.${slot} 0 ${item}`); }),
          0: (c) => (c.order(c.who, `claim-hit 0 ${h} 0`), c.order(c.who, `look -90 ${pitch(h)}`)), 4: click },
      });
}

if (MODE === 'give') {
  const ITEMS = ['iron_helmet', 'iron_chestplate', 'iron_leggings', 'iron_boots', 'elytra', 'carved_pumpkin', 'skeleton_skull', 'player_head', 'shield', 'stone', 'diamond_sword', 'totem_of_undying', 'filled_map', 'white_banner', 'lead', 'name_tag', 'armor_stand', 'turtle_helmet', 'wolf_armor',
    'leather_horse_armor', 'golden_helmet', 'bucket', 'arrow', 'torch', 'cow_spawn_egg', 'potion', 'apple'];
  for (const item of ITEMS)
    for (const full of [false, true])
      scene(`${item} on a ${full ? 'full' : 'bare'} stand`, 26, {
        at: { '-18': (c) => (full && dress(c), hand(c, item, ['stone', 'arrow', 'torch', 'apple'].includes(item) ? 5 : 1)), 0: (c) => (say(c, item), c.order(c.who, 'claim-hit 0 1 0')), 2: click, 14: click },
      });
  scene('a helmet in creative', 26, { game: 'creative', at: { '-18': (c) => hand(c, 'iron_helmet'), 2: click, 14: click } });
  scene('stone in creative on a full stand', 26, { game: 'creative', at: { '-18': (c) => (dress(c), hand(c, 'stone', 5)), 2: click, 14: click } });
  scene('an empty hand in creative on a full stand', 26, { game: 'creative', at: { '-18': dress, 0: (c) => c.order(c.who, 'claim-hit 0 1.8 0'), 2: click, 14: click } });
}

if (MODE === 'hits') {
  for (let apart = 1; apart <= 12; apart++) scene(`two hits ${apart} apart`, 50, { at: { '-18': dress, 0: (c) => (say(c, 'hits'), hit(c)), [apart]: hit } });
  scene('one hit', 60, { at: { '-18': dress, 0: (c) => (say(c, 'hit'), hit(c)) } });
  scene('four hits 20 apart', 100, { at: { 0: hit, 20: hit, 40: hit, 60: hit } });
  scene('one hit in creative', 40, { game: 'creative', at: { '-18': dress, 0: hit } });
  scene('a sword', 40, { at: { '-18': (c) => hand(c, 'diamond_sword'), 0: hit, 4: hit } });
  const by = (name, act, ticks = 80) => scene(name, ticks, { at: { '-18': dress, 0: act } });
  by('an arrow', (c) => c.run(`summon arrow ${c.text([0.5, 3, 0.5])}`));
  by('a blow of a mob', (c) => c.note('hurt', c.stand.applyDamage(4, { cause: 'entityAttack' })));
  by('/damage of 4', (c) => c.run(`damage @e[type=armor_stand,x=${c.origin.x},y=${c.origin.y},z=${c.origin.z},r=3] 4 entity_attack`, false));
  by('/damage of 4 of fire', (c) => c.run(`damage @e[type=armor_stand,x=${c.origin.x},y=${c.origin.y},z=${c.origin.z},r=3] 4 fire`, false));
  by('/damage of 20 of the void', (c) => c.run(`damage @e[type=armor_stand,x=${c.origin.x},y=${c.origin.y},z=${c.origin.z},r=3] 20 void`, false));
  by('/kill', (c) => c.stand.kill());
  by('an explosion', (c) => c.dimension.createExplosion({ x: c.origin.x + 2.5, y: c.origin.y, z: c.origin.z + 0.5 }, 2, { breaksBlocks: false }));
  by('fire', (c) => c.set([0, 0, 0], 'fire'), 300);
  by('lava', (c) => c.set([0, 0, 0], 'lava'), 120);
  by('a cactus beside it', (c) => (c.set([1, -1, 0], 'sand'), c.set([1, 0, 0], 'cactus'), c.stand.teleport({ x: c.origin.x + 0.9, y: c.origin.y, z: c.origin.z + 0.5 })), 120);
  by('falls 20', (c) => c.stand.teleport({ x: c.origin.x + 0.5, y: c.origin.y + 6, z: c.origin.z + 0.5 }), 80);
  by('no entity drops', (c) => (c.run('gamerule doentitydrops false'), hit(c)), 20);
  scene('no entity drops, second hit', 30, { at: { '-28': (c) => c.run('gamerule doentitydrops false'), 0: hit, 3: hit, 20: (c) => c.run('gamerule doentitydrops true') } });
}

if (MODE === 'place') {
  const place = (name, { yaw = -90, from = [-1.5, 0, 0.5], at = [0, -1, 0, 1], build, item = 'armor_stand', look = 40 } = {}) =>
    scene(name, 24, {
      stand: false, build,
      at: {
        '-18': (c) => (hand(c, item, 2), c.run(`tp ${c.who} ${c.origin.x + from[0]} ${c.origin.y + from[1]}.0 ${c.origin.z + from[2]} ${yaw} ${look}`)), '-10': (c) => c.order(c.who, `look ${yaw} ${look}`),
        0: (c) => (say(c, name), c.order(c.who, `use-on ${c.text(at.slice(0, 3))} ${at[3]}`)),
      },
    });
  for (let yaw = -180; yaw < 180; yaw += 15) place(`looking to ${yaw}`, { yaw });
  place('on a bottom slab', { at: [0, 0, 0, 1], build: (c) => c.set([0, 0, 0], 'smooth_stone_slab') });
  place('on a carpet', { at: [0, 0, 0, 1], build: (c) => c.set([0, 0, 0], 'white_carpet') });
  place('on short grass', { at: [0, 0, 0, 1], build: (c) => c.set([0, 0, 0], 'short_grass') });
  place('on snow', { at: [0, 0, 0, 1], build: (c) => c.set([0, 0, 0], 'snow_layer') });
  place('beside a block', { at: [2, 0, 0, 4], build: (c) => c.set([2, 0, 0], 'stone') });
  place('under a block', { at: [0, 3, 0, 0], build: (c) => c.set([0, 3, 0], 'stone') });
  place('under a ceiling one block up', { build: (c) => c.set([0, 1, 0], 'stone') });
  place('under a ceiling two blocks up', { build: (c) => c.set([0, 2, 0], 'stone') });
  place('where a cow stands', { build: (c) => c.summon('cow', [0, 0, 0], '0 0 minecraft:ageable_grow_up') });
  place('where a stand stands', { build: (c) => c.summon('armor_stand', [0, 0, 0]) });
  place('where an item lies', { build: (c) => c.drop([0, 0, 0], 'stone') });
  place('in water', { at: [0, -2, 0, 1], build: (c) => c.fill([0, -1, 0], [0, -1, 0], 'water') });
  for (const facing of [2, 3, 4, 5, 1, 0])
    scene(`a dispenser that faces ${facing}`, 40, {
      stand: false, build: (c) => c.run(`setblock ${c.text([3, 1, 0])} dispenser ["facing_direction"=${facing}]`), at: { '-18': (c) => c.put([3, 1, 0], 0, 'armor_stand', 2), 0: (c) => c.set([3, 2, 0], 'redstone_block') },
    });
  for (const item of ['iron_helmet', 'shield', 'elytra', 'carved_pumpkin', 'stone', 'white_banner'])
    scene(`a dispenser with ${item} before a stand`, 40, {
      build: (c) => c.run(`setblock ${c.text([1, 0, 0])} dispenser ["facing_direction"=4]`), at: { '-18': (c) => c.put([1, 0, 0], 0, item, 1), 0: (c) => c.set([1, 1, 0], 'redstone_block') },
    });
}

if (MODE === 'pose') {
  // The last scene of each plot stays and is saved with the world.
  for (let level = 1; level <= 15; level++) {
    const count = Math.ceil(((level - 1) / 14) * 1728) || 1;
    scene(`redstone ${level}`, 60, {
      build: (c) => {
        c.set([3, 0, 0], 'barrel');
        for (let slot = 0, left = count; left > 0; slot++, left -= 64) c.put([3, 0, 0], slot, 'stick', Math.min(64, left));
        c.run(`setblock ${c.text([1, 0, 0])} redstone_wire`);
        c.run(`setblock ${c.text([2, 0, 0])} unpowered_comparator ["minecraft:cardinal_direction"="east"]`, false);
      },
      at: { 0: (c) => (say(c, 'redstone comes to its feet'), c.set([0, 0, 0], 'redstone_wire')), 20: (c) => c.note('wire', [c.describe([0, 0, 0]), c.describe([1, 0, 0]), c.describe([2, 0, 0])]), 30: (c) => (say(c, 'the wire goes'), c.set([1, 0, 0], 'air')) },
    });
  }
  const clicks = {};
  for (let n = 0; n < 15; n++) clicks[6 * n + 6] = click;
  scene('fifteen sneaking clicks', 110, { at: { 0: (c) => (say(c, 'sneaks'), c.order(c.who, 'sneak on')), ...clicks } });
  scene('sneaking with a block in the hand', 40, { at: { '-18': (c) => hand(c, 'stone', 3), 0: (c) => (say(c, 'sneaks'), c.order(c.who, 'sneak on')), 6: click, 16: click } });
  scene('sneaking at a dressed stand', 40, { at: { '-18': dress, 0: (c) => (say(c, 'sneaks'), c.order(c.who, 'sneak on')), 6: click, 16: click } });
}

if (MODE === 'cushion') {
  const COLOURS = ['white', 'light_gray', 'gray', 'black', 'brown', 'red', 'orange', 'yellow', 'lime', 'green', 'cyan', 'light_blue', 'blue', 'purple', 'magenta', 'pink'];
  const lay = (name, { yaw = -90, colour = 'white', at = [0, -1, 0, 1], build, then = {}, ticks = 24, game } = {}) =>
    scene(name, ticks, {
      stand: false, build, game,
      at: {
        '-18': (c) => hand(c, `${colour}_cushion`, 3), '-10': (c) => c.order(c.who, `look ${yaw} 40`),
        0: (c) => (say(c, name), c.order(c.who, `use-on ${c.text(at.slice(0, 3))} ${at[3]}`)),
        4: (c) => ([c.stand] = all(c, ['minecraft:cushion'])),
        ...then,
      },
    });
  for (const colour of COLOURS) lay(colour, { colour });
  for (let yaw = -180; yaw < 180; yaw += 30) lay(`looking to ${yaw}`, { yaw });
  lay('on the side of a block', { at: [1, 0, 0, 4], build: (c) => c.set([1, 0, 0], 'stone') });
  lay('under a block', { at: [0, 2, 0, 0], build: (c) => c.set([0, 2, 0], 'stone') });
  for (const block of ['smooth_stone_slab', 'oak_fence', 'glass', 'oak_leaves', 'white_carpet', 'chest', 'snow_layer', 'short_grass', 'hopper', 'oak_stairs', 'dirt_path', 'soul_sand', 'white_bed', 'lantern', 'stone_brick_wall', 'magma'])
    lay(`on ${block}`, { at: [0, 0, 0, 1], build: (c) => c.run(`setblock ${c.text([0, 0, 0])} ${block}`) });
  lay('on water', { at: [0, -1, 0, 1], build: (c) => c.set([0, -1, 0], 'water') });
  lay('where one lies', { then: { 10: (c) => c.order(c.who, `use-on ${c.text([0, -1, 0])} 1`) } });
  lay('where somebody stands', { build: (c) => c.summon('cow', [0, 0, 0], '0 0 minecraft:ageable_grow_up') });
  const after = (name, act, ticks = 60, more = {}) => lay(`then ${name}`, { ticks, then: { 14: (c) => (say(c, name), act(c)), ...more } });
  after('a fist', hit);
  lay('then a fist in creative', { game: 'creative', then: { 14: hit } });
  after('a sneaking click', (c) => (c.order(c.who, 'sneak on'), click(c)));
  after('its block is taken away', (c) => c.set([0, -1, 0], 'air'), 100);
  after('an arrow', (c) => c.run(`summon arrow ${c.text([0.5, 3, 0.5])}`));
  after('a snowball', (c) => c.run(`summon snowball ${c.text([0.5, 3, 0.5])}`));
  after('an explosion', (c) => c.dimension.createExplosion({ x: c.origin.x + 2.5, y: c.origin.y, z: c.origin.z + 0.5 }, 2, { breaksBlocks: false }));
  after('fire', (c) => c.set([0, 0, 0], 'fire'), 200);
  after('lava', (c) => c.set([0, 0, 0], 'lava'), 80);
  after('water', (c) => c.set([1, 0, 0], 'water'), 80);
  after('/kill', (c) => c.stand?.kill());
  after('a block in its place', (c) => c.set([0, 0, 0], 'stone'));
  after('a piston', (c) => (c.run(`setblock ${c.text([2, 0, 0])} piston ["facing_direction"=5]`), c.set([3, 0, 0], 'redstone_block')), 80);
  after('a cow gets on', (c) => c.note('taken', (c.summon('cow', [1, 0, 1], '0 0 minecraft:ageable_grow_up'), c.stand?.getComponent('minecraft:rideable')?.addRider(all(c, ['minecraft:cow'])[0]) ?? 'no seat')), 60);
  const seat = (c) => {
    watch(c);
    const at = c.player(c.who)?.location;
    if (at) c.change('player at', off(c, at));
    c.change('seated', c.stand?.isValid ? c.stand.getComponent('minecraft:rideable')?.getRiders().map((e) => e.name ?? e.typeId.slice(10)) ?? 'no seat' : 'gone');
  };
  for (const yaw of [-90, 0, 45, 180])
    scene(`sat on, laid looking to ${yaw}`, 110, {
      stand: false, each: seat,
      at: {
        '-18': (c) => hand(c, 'red_cushion', 1), '-10': (c) => c.order(c.who, `look ${yaw} 40`), 0: (c) => (say(c, 'lays it'), c.order(c.who, `use-on ${c.text([0, -1, 0])} 1`)),
        4: (c) => ([c.stand] = all(c, ['minecraft:cushion'])), 10: (c) => (say(c, 'sits down'), c.stand && click(c)), 50: (c) => (say(c, 'gets up'), c.order(c.who, 'dismount')), 80: (c) => c.stand && click(c), 95: (c) => c.order(c.who, 'sneak on'),
      },
    });
  for (const facing of [4, 1]) scene(`a dispenser that faces ${facing}`, 40, {
    stand: false, build: (c) => c.run(`setblock ${c.text([3, 1, 0])} dispenser ["facing_direction"=${facing}]`), at: { '-18': (c) => c.put([3, 1, 0], 0, 'blue_cushion', 2), 0: (c) => c.set([3, 0, 0], 'redstone_block') },
  });
}
