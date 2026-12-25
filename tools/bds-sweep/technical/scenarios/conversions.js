// M4: a named mob that turns into another: what comes, and whether it keeps the name, a tag, what it wears and that it
// stays for good. Each stands in a glass cell with what turns it.
export const options = { spacing: 8, columns: 6, settle: 20, first: [8, 8], time: 'midnight', rules: ['dofiretick false'] };
export const scenarios = {};
const inside = (c, low, high, block) => c.fill([-1, low, -1], [1, high, 1], block);
const wet = (c) => (inside(c, 0, 4, 'water'), inside(c, 5, 5, 'glass'));
const snow = (c) => inside(c, 0, 2, 'powder_snow');
const bolt = (c) => c.summon('lightning_bolt', [0, 0, 0]);
const kill = (c) => c.one.isValid && c.one.kill();
const CASES = {
  'a zombie under water': ['zombie', wet, 1100],
  'a husk under water': ['husk', wet, 1100],
  'a skeleton in powder snow': ['skeleton', snow, 700],
  'a stray in powder snow': ['stray', snow, 700],
  'a piglin in the Overworld': ['piglin', undefined, 500],
  'a piglin brute in the Overworld': ['piglin_brute', undefined, 500],
  'a hoglin in the Overworld': ['hoglin', undefined, 500],
  'a slime that dies': ['slime', undefined, 60, kill, 'spawn_large'],
  'a magma cube that dies': ['magma_cube', undefined, 60, kill, 'spawn_large'],
  'a silverfish on stone': ['silverfish', (c) => (inside(c, 0, 0, 'air'), inside(c, -1, -1, 'stone')), 1100],
  'a pig struck by lightning': ['pig', undefined, 60, bolt],
  'a villager struck by lightning': ['villager', undefined, 60, bolt],
  'a mooshroom struck by lightning': ['mooshroom', undefined, 60, bolt],
  'a creeper struck by lightning': ['creeper', undefined, 60, bolt],
  'a villager killed by a zombie': ['villager', undefined, 1100, (c) => c.dimension.spawnEntity('minecraft:zombie', c.at([-0.4, 0, 0.5])).addEffect('strength', 20000, { amplifier: 4 })],
  'a calf that grows up': ['cow', undefined, 60, (c) => c.one.triggerEvent('minecraft:ageable_grow_up'), 'minecraft:entity_born'],
  'a tadpole that grows up': ['tadpole', (c) => inside(c, 0, 0, 'water'), 60, (c) => c.one.triggerEvent('ageable_grow_up')],
};
for (const [name, [kind, build, ticks, act, event]] of Object.entries(CASES))
  for (const named of [true, false])
    scenarios[`${name}${named ? '' : ', not named'}`] = {
      ticks,
      build(c) {
        c.fill([-2, 0, -2], [2, 5, 2], 'glass').fill([-1, 0, -1], [1, 5, 1], 'air');
        build?.(c);
      },
      at: {
        2(c) {
          const { x, y, z } = c.at([0.5, 0, 0.5]);
          c.run(`summon ${kind} ${x} ${y} ${z}${event ? ` 0 0 ${event}` : ''}`);
          [c.one] = c.dimension.getEntities({ type: `minecraft:${kind}`, location: { x, y, z }, maxDistance: 2 });
          if (named) c.one.nameTag = 'Kept';
          c.one.addTag('mark');
          c.run(`replaceitem entity @e[tag=mark,x=${x},y=${y},z=${z},r=2] slot.armor.head 0 golden_helmet`, false);
          c.run(`replaceitem entity @e[tag=mark,x=${x},y=${y},z=${z},r=2] slot.weapon.mainhand 0 iron_sword`, false);
        },
        20: (c) => act?.(c),
      },
      each(c, t) {
        if (t < 3) return;
        const here = c.entities([[-1, 0, -1], [1, 5, 1]]).filter((e) => !['minecraft:item', 'minecraft:xp_orb', 'minecraft:lightning_bolt'].includes(e.typeId)).map((e) => {
          // No component says what a mob wears, a selector does.
          e.addTag('asked');
          const worn = [['golden_helmet', 'slot.armor.head'], ['iron_sword', 'slot.weapon.mainhand']].filter(([item, location]) => {
            try {
              return c.dimension.runCommand(`testfor @e[tag=asked,hasitem={item=${item},location=${location}}]`).successCount > 0;
            } catch (error) {
              return false;
            }
          }).map(([item]) => item);
          e.removeTag('asked');
          return [e.typeId.slice(10), e.nameTag, e.getTags().join(' '), worn.join(' ')].join(' | ');
        });
        c.change('here', here.sort());
        if (t === ticks - 1) {
          c.note('items', c.entities([[-1, -1, -1], [1, 5, 1]]).filter((e) => e.typeId === 'minecraft:item').map((e) => c.stackOf(e)).sort());
          if (name.includes('silverfish')) c.note('stone', [-1, 0, 1].flatMap((x) => [-1, 0, 1].map((z) => c.describe([x, -1, z]))).filter((text) => !text.startsWith('stone')));
          c.entities([[-1, -1, -1], [1, 5, 1]]).forEach((e) => e.remove());
        }
      },
    };
