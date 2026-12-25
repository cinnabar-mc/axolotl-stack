// M12: allays: how far a jukebox makes one dance (only a dancing one takes an amethyst shard and is two), what it takes of a player and
// how it brings more of it, and how it heals.
import { hold, options, play, spawn } from './acts.js';
import { shared } from './shared.js';
import { ItemStack } from '@minecraft/server';

export { options };
const scenes = [];
const allays = (c) => c.dimension.getEntities({ type: 'minecraft:allay', location: c.at([0.5, 0, 3]), maxDistance: 9 });
const click = (c, p) => c.order(p, `interact-named ${c.one.id}`);
// In a cage of one block, which a click goes through.
const cage = (c) => (c.fill([-1, 0, 2], [1, 2, 4], 'glass'), c.fill([0, 0, 3], [0, 1, 3], 'air'), (c.one = spawn(c, 'allay', 0.5, 3.5, { still: false })));
for (const far of [2, 5, 8, 9, 10, 11, 12, 15])
  scenes.push({
    name: `a jukebox ${far} blocks above`,
    build(c, p) {
      hold(c, p, ['amethyst_shard', 4]);
      cage(c);
      c.run(`setblock ${c.text([0, far, 3])} jukebox`, false);
      c.block([0, far, 3]).getComponent('minecraft:record_player').setRecord('minecraft:music_disc_13', true);
    },
    acts: { 2: (c, p) => c.order(p, 'resync'), 60: click, 120: click },
    watch(c, p, say) {
      say('allays', allays(c).length);
      if (c.t % 200 === 199) (c.run(`setblock ${c.text([0, far, 3])} air`, false), allays(c).forEach((e) => e.remove()));
    },
  });
scenes.push({
  name: 'no jukebox',
  build: (c, p) => (hold(c, p, ['amethyst_shard', 4]), cage(c)),
  acts: { 2: (c, p) => c.order(p, 'resync'), 60: click },
  watch: (c, p, say) => say('allays', allays(c).length),
});
for (const health of [1, 10])
  scenes.push({
    name: `healing from ${health}`,
    build: (c, p) => (hold(c, p), cage(c), c.one.getComponent('minecraft:health').setCurrentValue(health)),
    watch: (c, p, say) => say('health', c.one.getComponent('minecraft:health').currentValue),
  });
for (const many of [1, 5])
  scenes.push({
    name: `brings ${many} cobblestone`,
    build(c, p) {
      hold(c, p, 'cobblestone');
      c.one = spawn(c, 'allay', 0.5, 3.5, { still: false });
    },
    acts: {
      2: (c, p) => c.order(p, 'resync'),
      20: click,
      40: (c) => (c.item = c.dimension.spawnItem(new ItemStack('minecraft:cobblestone', many), c.at([3.5, 0.2, 6.5]))),
    },
    watch(c, p, say) {
      const drops = c.dimension.getEntities({ type: 'minecraft:item', location: c.at([0.5, 0, 3]), maxDistance: 12 });
      say('lies there', drops.map((e) => c.stackOf(e)));
      const fresh = drops.find((e) => e.id !== c.item?.id);
      if (fresh) say('thrown', [fresh.location.x - c.one.location.x, fresh.location.y - c.one.location.y, fresh.location.z - c.one.location.z, ...Object.values(fresh.getVelocity())].map((n) => Math.round(n * 1e3) / 1e3));
      const held = c.player(p).getComponent('minecraft:inventory').container;
      let sum = 0;
      for (let i = 0; i < 36; i++) sum += held.getItem(i)?.amount ?? 0;
      say('player has', sum);
    },
  });
export const scenarios = play('allays', scenes.flatMap((s) => Array.from({ length: shared.times }, (_, i) => ({ ...s, name: `${s.name}, ${i}` }))), 200);
