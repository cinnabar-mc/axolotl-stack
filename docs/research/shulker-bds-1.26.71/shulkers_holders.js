// What holds a shulker and what may be in front of it. Every kind is put under one (it sits on it), beside one, over one's opening and into its
// own cell; then the holder is broken. One that has gone is taken away, so that it bothers nobody else.
import { EYE, RULES, clean, shulker, attempt, tick, vec, watch } from './shulkers.js';
const KINDS = ['stone', ['smooth_stone_slab', { 'minecraft:vertical_half': 'bottom' }], ['smooth_stone_slab', { 'minecraft:vertical_half': 'top' }], 'oak_fence', 'glass', 'glass_pane', 'mud', 'soul_sand', 'farmland', 'grass_path', 'oak_leaves', 'ice',
  'honey_block', 'slime', 'scaffolding', 'cobblestone_wall', ['stone_stairs', { weirdo_direction: 0, upside_down_bit: false }], ['stone_stairs', { weirdo_direction: 1, upside_down_bit: true }], 'chest', 'enchanting_table', 'hopper', 'cauldron', 'anvil', 'bed', 'cactus', 'snow_layer', 'white_carpet', 'oak_trapdoor', 'barrier',
  'piston', 'shulker_box', 'magma', 'lantern', 'end_rod', 'iron_bars', 'obsidian', 'tnt', 'glowstone', 'composter', 'azalea'];
const FRONT = ['stone', 'glass', ['smooth_stone_slab', { 'minecraft:vertical_half': 'bottom' }], ['smooth_stone_slab', { 'minecraft:vertical_half': 'top' }], 'white_carpet', 'torch', 'water', 'lava', 'short_grass', 'snow_layer', 'oak_fence', 'web', 'ladder', 'rail', 'light_block_15', 'oak_leaves', 'scaffolding', 'fire', 'redstone_wire', 'oak_trapdoor'];
const list = [];
for (const k of KINDS) { list.push(['on', k]); list.push(['beside', k]); }
for (const k of FRONT) { list.push(['front', k]); list.push(['front later', k]); list.push(['own', k]); }
const NEXT = { sides: [[1, 0, 0], [-1, 0, 0], [0, 0, 1], [0, 0, -1], [0, 1, 0]] };
list.push(['turns', 'all'], ['turns', 'east west'], ['turns', 'up north'], ['turns', 'south'], ['nothing', 'near'], ['pool', 'water']);
const W = 14;
export const options = { players: [EYE], stand: [[0.5, -45, 0.5, 0, 0]], settle: 40, time: 'midnight', areas: [[-80, -64, 79, 63]], rules: RULES };
const name = (k) => (Array.isArray(k) ? `${k[0]} ${Object.values(k[1]).join(' ')}` : k);
const put = (c, at, k) => (Array.isArray(k) ? c.set(at, k[0], k[1]) : c.set(at, k));
export const scenarios = {};
list.forEach(([how, k], i) => {
  const o = [(i % W) * 6 - 39, how === 'nothing' ? 60 : -56, Math.floor(i / W) * 6 - 36];
  scenarios[`${how}: ${name(k)}`] = {
    origin: o, ticks: 130,
    build(c) { if (i === 0) { clean(c); watch(c); } c.found = undefined; },
    each(c, t) {
      if (i === 0) tick(c, t);
      const gone = () => c.one && !c.gone && (!c.one.isValid || Math.hypot(c.one.location.x - c.home.x, c.one.location.y - c.home.y, c.one.location.z - c.home.z) > 0.6);
      if (t === 1) {
        if (how === 'on') put(c, [0, -1, 0], k);
        if (how === 'beside') put(c, [1, 0, 0], k);
        if (['front', 'front later', 'own', 'turns'].includes(how)) c.set([0, -1, 0], 'stone');
        if (how === 'front') { if (k === 'ladder' || k === 'torch') c.set([1, 1, 0], 'stone'); put(c, [0, 1, 0], k); }
        if (how === 'pool') { c.fill([-1, -1, -1], [1, 3, 1], 'glass'); c.fill([0, 0, 0], [0, 3, 0], 'water'); }
        const want = { all: [0, 1, 2, 3, 4], 'east west': [0, 1], 'up north': [4, 3], south: [2] }[k];
        if (how === 'turns') want.forEach((n) => c.set(NEXT.sides[n], 'stone'));
        if (how === 'turns' && k !== 'up north' && k !== 'all') return;
      }
      if (t === 6) { c.one = shulker(c, [0, 0, 0]); c.home = { ...c.one.location }; c.note('is', c.one.id); return; }
      if (t < 6) return;
      if (c.one.isValid) c.change('at', vec(c.one.location, c.origin));
      if (gone()) { c.gone = true; c.note('left', c.one.isValid ? vec(c.one.location, c.origin) : 'dead'); if (c.one.isValid) c.one.remove(); }
      if (c.gone) return;
      if (t === 60 && (how === 'own' || how === 'front later')) put(c, how === 'own' ? [0, 0, 0] : [0, 1, 0], k);
      if (t === 60 && (how === 'on' || how === 'turns' || how === 'pool')) c.set([0, -1, 0], 'air');
      if (t === 60 && how === 'beside') c.set([1, 0, 0], 'air');
      if (c.one.isValid) c.change('health', attempt(() => c.one.getComponent('minecraft:health').currentValue));
      if (t === 129) c.one.remove();
    },
  };
});
