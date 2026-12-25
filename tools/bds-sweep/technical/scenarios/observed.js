// R3: what an observer sees: blocks that change one state by /setblock, and blocks that change by themselves (water that
// comes, a crop that grows, a portal that forms, a note that plays). One observer on each looks east at the block.
export const options = { spacing: 8, columns: 14, settle: 40, first: [8, 8], time: 'noon', rules: ['dofiretick true'] };
export const scenarios = {};
const AT = [1, 0, 0];
const add = (name, build, act, { more = {}, ticks = 80 } = {}) => {
  scenarios[name] = {
    ticks,
    states: undefined,
    build(c) {
      build(c);
      c.run(`setblock ${c.text([0, 0, 0])} observer ["minecraft:facing_direction"="east"]`);
    },
    at: { 20: act, ...more },
    each(c, t) {
      if (t < 15) return;
      c.change('observer', c.describe([0, 0, 0]).includes('powered_bit=true'));
      c.change('block', c.describe(AT));
    },
  };
};
const put = (text, at = AT) => (c) => c.run(`setblock ${c.text(at)} ${text}`, false);
// By /setblock: from the first to the second.
for (const [name, from, to, floor] of [
  ['a crop a stage on', 'wheat ["growth"=3]', 'wheat ["growth"=4]', 'farmland'], ['farmland that gets wet', 'farmland ["moisturized_amount"=0]', 'farmland ["moisturized_amount"=7]'],
  ['a cauldron a third fuller', 'cauldron ["fill_level"=2]', 'cauldron ["fill_level"=4]'], ['a composter a layer fuller', 'composter ["composter_fill_level"=1]', 'composter ["composter_fill_level"=2]'],
  ['a cake with a bite', 'cake ["bite_counter"=0]', 'cake ["bite_counter"=1]'], ['a candle lit', 'candle ["lit"=false]', 'candle ["lit"=true]'], ['a campfire put out', 'campfire ["extinguished"=false]', 'campfire ["extinguished"=true]'],
  ['a trapdoor opened', 'trapdoor ["open_bit"=false]', 'trapdoor ["open_bit"=true]'], ['snow a layer higher', 'snow_layer ["height"=0]', 'snow_layer ["height"=1]'], ['a portal frame with an eye', 'end_portal_frame ["end_portal_eye_bit"=false]', 'end_portal_frame ["end_portal_eye_bit"=true]'],
  ['an anchor charged', 'respawn_anchor ["respawn_anchor_charge"=0]', 'respawn_anchor ["respawn_anchor_charge"=1]'], ['copper a stage older', 'copper_block', 'exposed_copper'], ['the same block again', 'stone', 'stone'], ['a sapling ready', 'oak_sapling ["age_bit"=false]', 'oak_sapling ["age_bit"=true]', 'grass_block'],
  ['leaves that will decay', 'oak_leaves ["update_bit"=false]', 'oak_leaves ["update_bit"=true]'], ['cactus age', 'cactus ["age"=0]', 'cactus ["age"=1]', 'sand'], ['cane age', 'reeds ["age"=0]', 'reeds ["age"=1]', 'sand'], ['a jigsaw turned', 'jigsaw ["rotation"=0]', 'jigsaw ["rotation"=1]'],
  ['a hopper switched off', 'hopper ["toggle_bit"=false]', 'hopper ["toggle_bit"=true]'], ['a barrel opened', 'barrel ["open_bit"=false]', 'barrel ["open_bit"=true]'], ['a stone turned into dirt', 'stone', 'dirt'], ['a block gone', 'stone', 'air'], ['a block come', 'air', 'stone'],
])
  add(name, (c) => (floor && c.set([1, -1, 0], floor), floor === 'sand' && c.set([2, -1, 0], 'water'), put(from)(c)), put(to));
// By themselves.
add('water that arrives', (c) => c.fill([0, 0, -1], [6, 0, -1], 'glass').fill([0, 0, 1], [6, 0, 1], 'glass'), put('water', [4, 0, 0]));
add('water that leaves', (c) => (c.fill([0, 0, -1], [6, 0, -1], 'glass').fill([0, 0, 1], [6, 0, 1], 'glass'), put('water', [4, 0, 0])(c)), put('air', [4, 0, 0]));
add('lava that arrives', (c) => c.fill([0, 0, -1], [4, 0, -1], 'stone').fill([0, 0, 1], [4, 0, 1], 'stone'), put('lava', [3, 0, 0]), { ticks: 160 });
add('a note block played', (c) => put('noteblock')(c), put('redstone_block', [2, 0, 0]));
add('dust that lights', (c) => c.fill([1, 0, 0], [3, 0, 0], 'redstone_wire'), put('redstone_block', [4, 0, 0]));
add('a repeater that turns on', (c) => put('unpowered_repeater ["minecraft:cardinal_direction"="west"]')(c), put('redstone_block', [2, 0, 0]));
add('a lamp that lights', (c) => put('redstone_lamp')(c), put('redstone_block', [2, 0, 0]), { more: { 40: put('air', [2, 0, 0]) } });
add('a door opened by power', (c) => put('wooden_door')(c), put('redstone_block', [2, 0, 0]));
add('an observer that fires', (c) => c.run(`setblock ${c.text(AT)} observer ["minecraft:facing_direction"="east"]`), put('stone', [2, 0, 0]));
add('a piston that goes out', (c) => put('piston ["facing_direction"=1]')(c), put('redstone_block', [2, 0, 0]), { more: { 40: put('air', [2, 0, 0]) } });
add('a block pushed in front', (c) => (put('piston ["facing_direction"=2]', [1, 0, -2])(c), put('stone', [1, 0, -1])(c)), put('redstone_block', [1, 0, -3]));
add('a block pulled away', (c) => (put('sticky_piston ["facing_direction"=2]', [1, 0, -2])(c), put('redstone_block', [1, 0, -3])(c), put('stone', [1, 0, -1])(c)), put('air', [1, 0, -3]));
add('a portal that forms and breaks', (c) => {
  // Its lowest inner block in front of the observer.
  c.fill([1, -1, -1], [1, 3, 2], 'obsidian').fill([1, 0, 0], [1, 2, 1], 'air');
}, put('fire', [1, 0, 1]), { more: { 50: put('air', [1, -1, 1]) }, ticks: 100 });
add('sand that lands', () => {}, put('sand', [1, 6, 0]));
add('a crop that grows by itself', (c) => (c.set([1, -1, 0], 'farmland'), c.set([2, -1, 0], 'water'), put('wheat ["growth"=0]')(c)), (c) => c.run('gamerule randomtickspeed 200'), { ticks: 200, more: { 190: (c) => c.run('gamerule randomtickspeed 0') } });
add('a fire that ages and dies', () => {}, put('fire'), { ticks: 400 });
add('a detector at sunset', (c) => put('daylight_detector')(c), (c) => c.run('time set 12500'), { ticks: 120, more: { 118: (c) => c.run('time set noon') } });
add('a sculk sensor that hears', (c) => put('sculk_sensor')(c), put('stone', [3, 0, 0]), { more: { 24: put('air', [3, 0, 0]) }, ticks: 120 });
add('a bell that rings', (c) => put('bell')(c), put('redstone_block', [2, 0, 0]));
add('a chest filled', (c) => put('chest')(c), (c) => c.put(AT, 0, 'stone', 64));
add('a jukebox given a disc', (c) => (put('jukebox')(c), put('hopper ["facing_direction"=0]', [1, 1, 0])(c)), (c) => c.put([1, 1, 0], 0, 'music_disc_cat', 1));
add('a furnace that lights', (c) => put('furnace')(c), (c) => (c.put(AT, 0, 'raw_iron', 1), c.put(AT, 1, 'coal', 1)), { ticks: 260 });
