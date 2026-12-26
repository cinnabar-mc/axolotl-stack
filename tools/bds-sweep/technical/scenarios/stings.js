// M12: who comes out of a hive that is broken, robbed or burnt beside a survival player, and whether they sting: three bees with nectar
// are inside when it happens.
import { hold, options, play } from './acts.js';
import { shared } from './shared.js';

export { options };
// BDS goes on breaking what is put where a player mined last: a hive that is mined has a place of its own.
const HIVE = [-2, 1, 1];
const MINED = [[2, 1, 1], [2, 1, 3], [2, 1, -1]];
const AT = 110;
const scenes = [];
const scene = (name, { block = 'beehive', honey = 0, tool, silk, fire, act, at = HIVE }) =>
  scenes.push({
    name,
    build(c, p) {
      hold(c, p, tool);
      if (silk) c.run(`enchant ${p} silk_touch`, false);
      c.run(`effect ${p} clear`, false);
      c.run(`effect ${p} health_boost infinite 50 true`, false);
      c.run(`effect ${p} instant_health 1 10 true`, false);
      c.run(`setblock ${c.text(at)} ${block} ["direction"=${at[0] < 0 ? 3 : 1},"honey_level"=${honey}]`, false);
      if (fire) c.run(`setblock ${c.text([at[0], 0, at[2]])} campfire`, false);
      for (let i = 0; i < 3; i++) {
        const one = c.dimension.spawnEntity('minecraft:bee', c.at([at[0] < 0 ? -0.3 : 1.3, 1.2, at[2] + 0.1 + 0.4 * i]), { spawnEvent: 'minecraft:spawn_adult' });
        one.triggerEvent('collected_nectar');
        one.triggerEvent('find_hive_event');
        c.mobs.push(['bee', one]);
      }
      c.health = 0;
      c.blows = 0;
    },
    acts: { 2: (c, p) => c.order(p, 'resync'), [AT]: act ?? (() => {}), [AT + 12]: (c, p) => c.order(p, 'release'), [AT + 16]: (c, p) => c.order(p, 'stop') },
    watch(c, p, say) {
      const bees = c.dimension.getEntities({ type: 'minecraft:bee', location: c.at([0.5, 0, 0.5]), maxDistance: 14 });
      say('bees outside', bees.length);
      say('hive', c.describe(at).match(/honey_level=\d/)?.[0] ?? 'gone');
      const who = c.player(p);
      const health = who.getComponent('minecraft:health').currentValue;
      if (health < c.health - 0.5) say('hurt', (c.blows += 1));
      c.health = health;
      say('poisoned', who.getEffects().some((e) => e.typeId.includes('poison')));
      if (c.t % 180 === 179) bees.forEach((e) => e.remove());
    },
  });
const mine = (n) => ({ at: MINED[n], tool: 'diamond_axe', act: (c, p) => c.order(p, `mine ${c.text(MINED[n])} 4 4`) });
const use = (c, p) => c.order(p, `use-on ${c.text(HIVE)} 5`);
scene('not at all', {});
scene('broken by hand', mine(0));
scene('broken by hand over a campfire', { fire: true, ...mine(1) });
scene('broken with silk touch', { silk: true, ...mine(2) });
scene('/setblock destroy', { act: (c) => c.run(`setblock ${c.text(HIVE)} air destroy`) });
scene('an explosion', { act: (c) => c.dimension.createExplosion(c.at([-1.5, 1.5, 1.5]), 1, { breaksBlocks: true }) });
scene('a piston', { act: (c) => (c.run(`setblock ${c.text([-2, -1, 1])} redstone_block`), c.run(`setblock ${c.text([-2, 0, 1])} piston ["facing_direction"=1]`)) });
scene('sheared', { honey: 5, tool: 'shears', act: use });
scene('sheared over a campfire', { honey: 5, tool: 'shears', fire: true, act: use });
scene('bottled', { honey: 5, tool: 'glass_bottle', act: use });
scene('sheared by a dispenser', {
  honey: 5,
  act(c) {
    c.run(`setblock ${c.text([-2, 1, 2])} dispenser ["facing_direction"=2]`);
    c.put([-2, 1, 2], 0, 'shears');
    c.run(`setblock ${c.text([-2, 1, 3])} redstone_block`);
  },
});
// A bee's sense for hives reaches 16 blocks: three players far enough apart.
const every = Array.from({ length: shared.times }, (_, i) => scenes.map((s) => ({ ...s, name: `${s.name}, ${i}` }))).flat();
const list = [];
while (every.length) for (let i = 0; i < 8; i++) list.push(([0, 3, 5].includes(i) && every.shift()) || { name: '-', build: (c, p) => c.run(`gamemode creative ${p}`, false), watch: () => {} });
export const scenarios = play('stings', list, 280);
