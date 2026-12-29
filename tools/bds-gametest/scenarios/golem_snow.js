// The snow golem: where, when and how fast it leaves snow, and what heat, rain and snowfall do to it.
// The biome is the world's (`docs/research/golems-bds-1.26.71/biome_run.py BIOME`), the weather the scene's.
import { world } from '@minecraft/server';

const health = (e) => e.getComponent('minecraft:health');
export const scenarios = {};
// The first air at these heights of the world; an arena starts at -60.
const up = (y) => y + 60;

const FLOORS = ['grass_block', 'stone', 'ice', 'packed_ice', 'glass', 'oak_leaves', 'oak_slab', 'smooth_stone_slab', 'farmland', 'grass_path', 'barrier', 'hay_block', 'soul_sand', 'mud', 'slime', 'magma', 'oak_stairs', 'white_carpet'];
const IN = ['air', 'short_grass', 'poppy', 'snow_layer', 'water', 'white_carpet', 'fire', 'web', 'rail', 'torch', 'vine', 'light_block_10'];
const row = (names, under) => ({
  ticks: 30 + names.length * 10, size: [names.length * 2 + 1, 8, 5], blocks: [[0, 0, 2], [names.length * 2, 1, 2]],
  build: (a) => names.forEach((name, i) => a.run(`setblock ${a.text([i * 2 + 1, under ? -1 : 0, 2])} ${name}`, false)),
  run: async (a) => {
    const golem = a.spawn('snow_golem', [0, 4, 2], { label: 'golem' });
    golem.addEffect('resistance', 9999, { amplifier: 4 });
    for (let i = 0; i < names.length; i++) {
      const at = a.middle([i * 2 + 1, 0, 2]);
      if (names[i].endsWith('slab')) at.y += 0.5;
      a.note('stands', names[i]);
      for (let t = 0; t < 8; t++) { golem.teleport(at); await a.wait(1); }
    }
  },
});
const griefing = { off: { mobGriefing: false }, on: {} };
for (const [name, rules] of Object.entries(griefing)) {
  scenarios[`floors griefing ${name}`] = { ...row(FLOORS, true), rules };
  scenarios[`fillers griefing ${name}`] = { ...row(IN, false), rules };
}
// Where in its box: near an edge, over a corner. How soon: a block a tick, and thrown through the air.
scenarios.corners = {
  repeat: 2, ticks: 120, size: [16, 8, 16], blocks: [[0, 0, 0], [15, 0, 15]],
  run: async (a) => {
    const golem = a.spawn('snow_golem', [1, 0, 1], { label: 'golem' });
    for (const at of [[3.05, 0, 3.05], [6.95, 0, 6.5], [9.5, 0, 9.95], [12.99, 0, 12.99], [3.5, 0.3, 12.5], [6.5, 1.5, 12.5]]) {
      a.note('at', at);
      for (let t = 0; t < 4; t++) { golem.teleport(a.at(at)); await a.wait(1); }
    }
    golem.teleport(a.at([0.5, 0, 14.5]));
    await a.wait(3);
    for (let x = 1; x < 16; x++) { golem.teleport(a.at([x + 0.5, 0, 14.5])); await a.wait(1); }
  },
};
scenarios.strolls = { repeat: 4, ticks: 600, size: [16, 8, 16], blocks: [[0, 0, 0], [15, 0, 15]], run: async (a) => void a.spawn('snow_golem', [8, 0, 8], { label: 'golem' }) };

// Heights and weather: a platform at each height, open to the sky; one more golem under a roof.
for (const weather of ['Clear', 'Rain', 'Thunder']) scenarios[`heights ${weather}`] = {
  ticks: 330, size: [16, 340, 16], walls: false, rules: { mobGriefing: true, naturalRegeneration: false },
  build: (a) => { for (const [i, y] of [60, 100, 140, 200, 240, 280, 310].entries()) { const x = (i % 4) * 4, z = i < 4 ? 0 : 8; a.fill([x, up(y) - 1, z], [x + 2, up(y) - 1, z + 6], 'stone'); a.fill([x, up(y) + 3, z + 4], [x + 2, up(y) + 3, z + 6], 'stone'); } },
  run: async (a) => {
    world.getDimension('overworld').setWeather(weather, 20000);
    // The rain is there, and falls, after its fade.
    await a.wait(200);
    const all = [];
    for (const [i, y] of [60, 100, 140, 200, 240, 280, 310].entries())
      for (const [place, dz] of [['open', 1], ['roof', 5]]) {
        const at = [(i % 4) * 4 + 1, up(y), (i < 4 ? 0 : 8) + dz];
        const one = a.dimension.spawnEntity('minecraft:snow_golem', a.middle(at), { initialPersistence: true });
        const enderman = place === 'open' ? null : undefined;
        all.push({ name: `${y} ${place}`, at, one, lost: [], last: 4, enderman });
      }
    for (let t = 0; t < 80; t++) {
      for (const g of all) {
        if (!g.one.isValid) { if (!g.gone) g.gone = t; continue; }
        g.one.teleport(a.middle(g.at));
        const hp = health(g.one).currentValue;
        if (hp < g.last) g.lost.push([t, g.last - hp]);
        g.last = hp;
      }
      await a.wait(1);
    }
    for (const g of all) a.note(g.name, { lost: g.lost, gone: g.gone ?? null, snow: a.block(g.at)?.typeId, over: a.block([g.at[0], g.at[1], g.at[2] + 1])?.typeId });
    world.getDimension('overworld').setWeather('Clear', 20000);
    await a.wait(20);
  },
};
// To the block: 25 golems on columns of their own from `from` up, `step` apart: which leave snow (0.81), which melt (1.0).
for (const [from, step] of [[62, 1], [88, 1], [100, 4], [178, 1], [130, 2], [200, 4]]) scenarios[`from ${from} by ${step}`] = {
  ticks: 60, size: [16, 300, 16], walls: false,
  build: (a) => { for (let i = 0; i < 25; i++) a.set([(i % 5) * 3 + 1, up(from + i * step) - 1, Math.floor(i / 5) * 3 + 1], 'stone'); },
  run: async (a) => {
    const all = Array.from({ length: 25 }, (_, i) => ({ y: from + i * step, at: [(i % 5) * 3 + 1, up(from + i * step), Math.floor(i / 5) * 3 + 1] }));
    for (const g of all) g.one = a.dimension.spawnEntity('minecraft:snow_golem', a.middle(g.at), { initialPersistence: true });
    // Before they stroll off their block.
    for (let t = 0; t < 6; t++) { for (const g of all) { g.one.teleport(a.middle(g.at)); if (health(g.one).currentValue < 4) g.melts = true; } await a.wait(1); }
    a.note('snow at', all.filter((g) => a.block(g.at)?.typeId === 'minecraft:snow_layer').map((g) => g.y));
    a.note('melts at', all.filter((g) => g.melts).map((g) => g.y));
  },
};
// Whom rain and snowfall hurt: the filter of all three is the same.
scenarios.fall = {
  ticks: 260, size: [16, 8, 16], rules: { naturalRegeneration: false },
  run: async (a) => {
    a.dimension.setWeather('Rain', 20000);
    await a.wait(120);
    ['snow_golem', 'enderman', 'blaze'].forEach((kind, i) => { for (let n = 0; n < 3; n++) a.spawn(kind, [2 + i * 5, 0, 2 + n * 5], { label: kind }); });
    a.note('falls');
    await a.wait(80);
    a.dimension.setWeather('Clear', 20000);
    await a.wait(20);
  },
};
// The same heights in a world with terrain (`terrain_run.py`, seed 12345): a savanna and a jungle where BDS made them.
const PLACES = { savanna: [-824, -152], jungle: [-600, -440] };
for (const [biome, from] of [['savanna', 150], ['savanna', 210], ['jungle', 110], ['jungle', 170]]) scenarios[`terrain ${biome} ${from}`] = {
  limit: 1500, size: [16, 8, 16], walls: false,
  run: async (a) => {
    const [x, z] = PLACES[biome];
    await world.tickingAreaManager.createTickingArea(`terrain${a.serial}`, { dimension: a.dimension, from: { x: x - 16, y: 0, z: z - 16 }, to: { x: x + 16, y: 0, z: z + 16 } });
    const all = [];
    for (let i = 0; i < 25; i++) {
      const at = { x: x + (i % 5) * 2 - 4, y: from + i * 4, z: z + Math.floor(i / 5) * 2 - 4 };
      a.dimension.setBlockType({ ...at, y: at.y - 1 }, 'minecraft:stone');
      all.push({ at, y: at.y, biome: a.dimension.getBiome(at).id });
    }
    for (const g of all) g.one = a.dimension.spawnEntity('minecraft:snow_golem', { x: g.at.x + 0.5, y: g.at.y, z: g.at.z + 0.5 }, { initialPersistence: true });
    for (let t = 0; t < 6; t++) { for (const g of all) { g.one.teleport({ x: g.at.x + 0.5, y: g.at.y, z: g.at.z + 0.5 }); if (health(g.one).currentValue < 4) g.melts = true; } await a.wait(1); }
    a.note('biomes', [...new Set(all.map((g) => g.biome))]);
    a.note('snow at', all.filter((g) => a.dimension.getBlock(g.at)?.typeId === 'minecraft:snow_layer').map((g) => g.y));
    a.note('melts at', all.filter((g) => g.melts).map((g) => g.y));
    for (const g of all) if (g.one.isValid) g.one.remove();
  },
};
// One kind at a time: snow golems and blazes shoot each other.
for (const [biome, x, z] of [['ice_plains', 456, 776], ['plains', -312, 424]]) scenarios[`terrain fall ${biome}`] = {
  limit: 900, walls: false, rules: { naturalRegeneration: false },
  run: async (a) => {
    a.dimension.setWeather('Rain', 20000);
    await world.tickingAreaManager.createTickingArea(`terrain${a.serial}`, { dimension: a.dimension, from: { x: x - 16, y: 0, z: z - 16 }, to: { x: x + 16, y: 0, z: z + 16 } });
    await a.wait(120);
    a.note('biome', a.dimension.getBiome({ x, y: 160, z }).id);
    const causes = {};
    const heard = world.afterEvents.entityHurt.subscribe((e) => { const key = `${e.hurtEntity.typeId} ${e.damageSource.cause}`; causes[key] = (causes[key] ?? 0) + 1; });
    for (const kind of ['snow_golem', 'enderman', 'blaze']) {
      const all = [];
      for (let n = 0; n < 3; n++) {
        const at = { x: x + n * 4 - 4, y: 159, z };
        a.dimension.setBlockType(at, 'minecraft:stone');
        all.push(a.dimension.spawnEntity(`minecraft:${kind}`, { x: at.x + 0.5, y: 160, z: at.z + 0.5 }, { initialPersistence: true }));
      }
      await a.wait(35);
      a.note(kind, { ...causes });
      for (const one of all) if (one.isValid) one.remove();
    }
    world.afterEvents.entityHurt.unsubscribe(heard);
    a.dimension.setWeather('Clear', 20000);
  },
};
// Its shots and that no blow of its own ever lands.
for (const kind of ['blaze', 'zombie']) scenarios[`shots ${kind}`] = {
  repeat: 3, ticks: 400, size: [12, 8, 7],
  run: async (a) => {
    const golem = a.spawn('snow_golem', [2, 0, 3], { label: 'golem' });
    const foe = await a.grown(kind, [kind === 'zombie' ? 3 : 6, 0, 3], { label: 'foe' });
    for (const one of [golem, foe]) one.addEffect('health_boost', 9999, { amplifier: 200 });
    for (let t = 0; t < 395; t++) { for (const one of [golem, foe]) if (one.isValid) health(one).setCurrentValue(health(one).effectiveMax); await a.wait(1); }
  },
};
