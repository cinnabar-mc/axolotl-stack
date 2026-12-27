// What a client is told about golems (`--observer`, one arena): blows, snowballs, poppies offered, a copper golem at its chests, one that turns to a statue.
// Nine cells of stone, the observer above the middle one. `id` notes the runtime ids a capture knows them by only through their places: each cell has its own.
import { ItemStack } from '@minecraft/server';

const health = (e) => e.getComponent('minecraft:health');
const CELL = 10;
export const scenarios = {
  wire: {
    size: [30, 8, 30], ticks: 1300,
    build: (a) => { for (const n of [9, 19, 29]) { a.fill([n, 0, 0], [n, 5, 29], 'stone'); a.fill([0, 0, n], [29, 5, n], 'stone'); } },
    run: async (a) => {
      const cell = (x, z) => ([dx, y, dz]) => [x * CELL + dx, y, z * CELL + dz];
      a.observer([14, 7, 14]);
      await a.wait(60);
      a.mark('start');
      const tough = [];
      const hard = (e) => { e.addEffect('health_boost', 99999, { amplifier: 200 }); tough.push(e); return e; };
      // 0,0: an iron golem and a husk. 1,0: a snow golem and a zombie.
      let at = cell(0, 0);
      hard(a.spawn('iron_golem', at([2, 0, 4]), { label: 'fighter' })); hard(await a.grown('husk', at([6, 0, 4]), { label: 'husk' }));
      at = cell(1, 0);
      hard(a.spawn('snow_golem', at([2, 0, 4]), { label: 'thrower' })); hard(await a.grown('zombie', at([6, 0, 4]), { label: 'zombie' }));
      // Poppies: nobody near, a child, a grown villager, a copper golem.
      at = cell(2, 0); a.spawn('iron_golem', at([4, 0, 4]), { label: 'alone' });
      at = cell(0, 1); a.spawn('iron_golem', at([2, 0, 4]), { label: 'with child' }); a.spawn('villager_v2', at([6, 0, 4]), { label: 'child', spawnEvent: 'minecraft:entity_born' });
      at = cell(0, 2); a.spawn('iron_golem', at([2, 0, 4]), { label: 'with villager' }); a.spawn('villager_v2', at([6, 0, 4]), { label: 'grown', spawnEvent: 'minecraft:become_nitwit' });
      at = cell(1, 2); a.spawn('iron_golem', at([2, 0, 4]), { label: 'with copper' }); a.spawn('copper_golem', at([6, 0, 4]), { label: 'taker', spawnEvent: 'minecraft:from_player_default' });
      // A copper golem at its chests, and one that is oxidized.
      at = cell(2, 1); a.set(at([2, 0, 4]), 'copper_chest'); a.set(at([6, 0, 4]), 'chest');
      await a.wait(1);
      a.block(at([2, 0, 4])).getComponent('minecraft:inventory').container.setItem(0, new ItemStack('minecraft:stone', 40));
      a.spawn('copper_golem', at([4, 0, 2]), { label: 'carrier', spawnEvent: 'minecraft:from_player_default' });
      at = cell(2, 2); a.spawn('copper_golem', at([4, 0, 4]), { label: 'old', spawnEvent: 'minecraft:from_player_oxidized' });
      for (let t = 0; t < 1150; t++) { if (t % 10 === 0) for (const e of tough) if (e.isValid) health(e).setCurrentValue(health(e).effectiveMax); await a.wait(1); }
      a.mark('end');
    },
    each: (a) => { for (const e of a.dimension.getEntities({ type: 'minecraft:copper_golem', location: a.at([0, 0, 0]), maxDistance: 60 })) for (const p of ['chest_interaction', 'has_flower']) a.change(a.label(e), p, e.getProperty(`minecraft:${p}`)); },
  },
  // To whom poppies are offered, and how often: forty golems alone, forty with a child each near, ten children, ten grown villagers and copper golems elsewhere.
  poppies: {
    size: [46, 8, 46], ticks: 2500,
    build: (a) => { a.fill([22, 0, 0], [22, 4, 45], 'stone'); a.fill([0, 0, 22], [45, 4, 22], 'stone'); },
    run: async (a) => {
      a.observer([22, 6, 22]);
      await a.wait(60);
      const near = (n, z) => [1 + (n % 8) * 2.5, 0, z + Math.floor(n / 8) * 4];
      const put = (name, at, options) => a.dimension.spawnEntity(`minecraft:${name}`, a.at(at), { initialPersistence: true, ...options });
      for (let n = 0; n < 40; n++) put('iron_golem', near(n, 1));
      for (let n = 0; n < 40; n++) {
        const [x, y, z] = near(n, 1);
        put('iron_golem', [x + 24, y, z]);
        if (n % 2) put('villager_v2', [x + 24, y, z + 2], { spawnEvent: 'minecraft:entity_born' });
      }
      for (let n = 0; n < 40; n++) { const [x, y, z] = near(n, 25); put('iron_golem', [x, y, z]); if (n % 2) put('villager_v2', [x, y, z + 2], { spawnEvent: 'minecraft:become_nitwit' }); }
      for (let n = 0; n < 40; n++) { const [x, y, z] = near(n, 25); put('iron_golem', [x + 24, y, z]); if (n % 2) put('copper_golem', [x + 24, y, z + 2], { spawnEvent: 'minecraft:from_player_default' }); }
      a.read = () => {};
      a.mark('start');
      const had = new Set();
      for (let t = 0; t < 2300; t++) {
        for (const e of a.dimension.getEntities({ type: 'minecraft:copper_golem', location: a.at([22, 0, 22]), maxDistance: 60 }))
          if (!had.has(e.id) && e.getProperty('minecraft:has_flower')) { had.add(e.id); a.note('has a flower', a.local(e.location)); }
        await a.wait(1);
      }
      a.mark('end');
    },
  },
};
