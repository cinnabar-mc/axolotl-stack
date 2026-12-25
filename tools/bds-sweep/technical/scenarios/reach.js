// M4: how far from the eye to the nearest point of a mob's box a player's click and blow reach, in survival and creative,
// with and without a wall between.
import { aim, give, options, shifts, sweep, taken } from './clicks.js';

export { options };
const LENGTH = 12;
const EYE = 1.62;
// What is clicked, with what, and what tells that it worked. Sizes: width and height of the box.
const USES = {
  'a name tag on a cow': ['cow', 0.9, 1.3, 'name_tag', (c) => c.one.nameTag === 'Reach'],
  'a lead on a cow': ['cow', 0.9, 1.3, 'lead', (c) => c.one.getComponent('minecraft:leashable').isLeashed],
  'wheat for a cow': ['cow', 0.9, 1.3, 'wheat', (c, player) => taken(c, player) === 1],
  'a bucket for a cow': ['cow', 0.9, 1.3, 'bucket', (c, player) => JSON.stringify(c.carried(player)).includes('milk_bucket')],
  'shears on a sheep': ['sheep', 0.9, 1.3, 'shears', (c) => !!c.one.getComponent('minecraft:is_sheared')],
  'dye on a sheep': ['sheep', 0.9, 1.3, 'blue_dye', (c) => c.one.getComponent('minecraft:color')?.value === 11],
  'a hand on a minecart': ['minecart', 0.98, 0.7, undefined, (c, player) => !!c.player(player).getComponent('minecraft:riding')],
  'a blow at a cow': ['cow', 0.9, 1.3, undefined, (c) => c.one.getComponent('minecraft:health').currentValue < c.one.getComponent('minecraft:health').effectiveMax],
};
const trials = [];
for (const [use, facts] of Object.entries(USES))
  for (const [mode, distances] of [['survival', [2.9, 3.1, 4, 4.9, 5.1, 5.5, 5.9, 6.1, 6.5, 6.9, 7.1, 8]], ['creative', [5, 6.5, 8, 9.9, 10.1, 11, 11.9, 12.1, 13, 13.9, 14.1]]])
    for (const wall of ['', 'glass', 'stone'])
      for (const distance of wall ? [distances[1], distances[5], distances[6], distances[7]] : distances) trials.push({ use, facts, mode, wall, distance });
export const scenarios = shifts('reach', trials, LENGTH, (c) => c.fill([-1, 0, -1], [1, 4, 16], 'air'), (c, { use, facts: [kind, wide, high, item, worked], mode, wall, distance }, k, player) => {
  if (k === 0) {
    sweep(c);
    c.player(player).getComponent('minecraft:riding')?.entityRidingOn?.getComponent('minecraft:rideable').ejectRiders();
    c.run(`gamemode ${mode} ${player}`, false);
    c.run(`tp ${player} ${c.at([0, 0, 0]).x + 0.5} ${c.origin.y} ${c.at([0, 0, 0]).z + 0.5}`);
    c.fill([-2, 0, 2], [2, 4, 2], wall || 'air');
    if (item) give(c, player, `minecraft:${item}`);
    else c.run(`clear ${player}`, false);
    if (item === 'name_tag') {
      const box = c.player(player).getComponent('minecraft:inventory').container;
      const tag = box.getItem(0);
      tag.nameTag = 'Reach';
      box.setItem(0, tag);
    }
    const down = Math.max(EYE - high, 0);
    c.far = Math.sqrt(distance ** 2 - down ** 2) + wide / 2;
    c.one = c.dimension.spawnEntity(`minecraft:${kind}`, c.at([0.5, kind === 'minecart' ? 0.36 : 0, 0.5 + c.far]));
    if (kind !== 'minecart') c.one.addEffect('slowness', 20000, { amplifier: 255, showParticles: false });
    aim(c, player, { yaw: 0, pitch: Math.round((Math.atan2(EYE - high / 2, c.far) * 180) / Math.PI) });
  }
  if (k === 5) {
    c.stood = Math.round((c.one.location.z - c.origin.z - 0.5 - c.far) * 1000) / 1000;
    c.order(player, `${use.includes('blow') ? 'attack' : 'interact'}-named ${c.one.id}`);
  }
  if (k === LENGTH - 2) {
    let done;
    try {
      done = worked(c, player);
    } catch (error) {
      done = `${error}`.slice(0, 60);
    }
    c.note(`${use}, ${mode}${wall ? `, behind ${wall}` : ''}, ${distance}`, c.stood ? [done, c.stood] : done);
  }
});
