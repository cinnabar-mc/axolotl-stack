// M8: captains: where the banner sits, and what twenty of them leave when they die.
export const options = { settle: 40, areas: [[0, 0, 64, 64]], rules: ['mobgriefing false'], time: 'midnight' };
export const scenarios = {};
const EVENTS = [['pillager', 'minecraft:spawn_as_illager_captain'], ['pillager', 'minecraft:spawn_as_patrol_follower'], ['pillager', 'minecraft:spawn_for_raid'], ['vindicator', 'minecraft:spawn_as_illager_captain'], ['vindicator', 'minecraft:spawn_for_raid'], ['evocation_illager', 'minecraft:spawn_for_raid']];
let n = 0;
for (const [kind, event] of EVENTS) {
  const at = n++;
  scenarios[`${kind}, ${event}`] = {
    origin: [6 + 8 * (at % 6), -59, 6 + 8 * Math.floor(at / 6)],
    ticks: 460,
    build: (c) => c.fill([-2, -1, -2], [2, 4, 2], 'glass').fill([-1, 0, -1], [1, 3, 1], 'air'),
    each(c, t) {
      if (t < 20 || t >= 440) return;
      const k = t % 20;
      if (k === 0) {
        c.one = c.dimension.spawnEntity(`minecraft:${kind}`, c.at([0.5, 0, 0.5]), { spawnEvent: event });
      }
      if (k === 5) {
        const worn = [];
        for (const slot of ['weapon.mainhand', 'weapon.offhand', 'armor.head', 'armor.chest', 'armor.legs', 'armor.feet'])
          if (c.one.runCommand(`testfor @s[hasitem={item=banner,location=slot.${slot}}]`).successCount) worn.push(slot);
        c.change('banner in', worn);
        c.change('captain', c.one.hasComponent('minecraft:is_illager_captain'));
        c.one.applyDamage(1000);
      }
      if (k === 19) {
        const left = c.entities([[-1, 0, -1], [1, 3, 1]]).filter((e) => e.typeId === 'minecraft:item');
        c.note('leaves', left.map((e) => c.stackOf(e)).sort());
        left.forEach((e) => e.remove());
      }
    },
  };
}
