// M4: how far from the eye to the nearest point of a mob's box a player's click and blow reach, in survival and creative,
// with and without a wall between.
import { spawnGrown } from './acts.js';
import { PLAYERS, aim, give, options, shifts, sweep, taken } from './clicks.js';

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
  for (const [mode, distances] of [['survival', [3, 4, 5, 5.5, 5.9, 5.95, 6.05, 6.1, 6.5, 7]], ...(use.startsWith('wheat') ? [] : [['creative', [6.5, 10, 11, 11.2, 11.4, 11.5, 11.6, 11.7, 11.8, 11.9, 12.1, 13]]])])
    for (const wall of ['', 'glass', 'stone'])
      for (const distance of wall ? [distances[1], distances[4], distances[7]] : distances) trials.push({ use, facts, mode, wall, distance });
// Is it the box or the place that counts? Mobs of every size, by the distance from the eye to their feet.
const named = (c) => c.one.nameTag === 'Reach';
const hurt = (c) => c.one.getComponent('minecraft:health').currentValue < c.one.getComponent('minecraft:health').effectiveMax;
for (const [use, facts] of Object.entries({
  'a name tag on a ravager, its place': ['ravager', 1.95, 2.2, 'name_tag', named], 'a name tag on a happy ghast, its place': ['happy_ghast', 4, 4, 'name_tag', named],
  'a name tag on a rabbit, its place': ['rabbit', 0.49, 0.6, 'name_tag', named], 'a blow at a warden, its place': ['warden', 0.9, 2.9, undefined, hurt], 'a blow at a cow, its place': ['cow', 0.9, 1.3, undefined, hurt],
}))
  for (const [mode, distances] of [['survival', [5, 6, 6.4, 6.6, 6.68, 6.7, 6.705, 6.71, 6.715, 6.72, 6.74, 6.8, 7, 7.5, 8.5]], ['creative', [11, 11.9, 11.98, 11.99, 12.01, 12.02, 12.1, 13, 14]]])
    for (const distance of distances) trials.push({ use, facts, mode, wall: '', distance });
export const scenarios = shifts('reach', trials, LENGTH, () => {}, (c, { use, facts: [kind, wide, high, item, worked], mode, wall, distance }, k, player) => {
  // The two rows of players look away from each other, or one's far mobs stand in the other's place.
  const way = PLAYERS.indexOf(player) < 4 ? -1 : 1;
  if (k === 0) {
    sweep(c);
    c.run(`gamemode ${mode} ${player}`, false);
    c.run(`tp ${player} ${c.at([0, 0, 0]).x + 0.5} ${c.origin.y} ${c.at([0, 0, 0]).z + 0.5}`);
    c.fill([-2, 0, 2 * way], [2, 4, 2 * way], wall || 'air');
    if (item) give(c, player, `minecraft:${item}`);
    else c.run(`clear ${player}`, false);
    if (item === 'name_tag') {
      const box = c.player(player).getComponent('minecraft:inventory').container;
      const tag = box.getItem(0);
      tag.nameTag = 'Reach';
      box.setItem(0, tag);
    }
    const down = Math.max(EYE - high, 0);
    c.far = use.endsWith('its place') ? Math.sqrt(distance ** 2 - EYE ** 2) : Math.sqrt(distance ** 2 - down ** 2) + wide / 2;
    c.one = spawnGrown(c, kind, [0.5, kind === 'minecart' ? 0.36 : 0, 0.5 + way * c.far]);
    if (kind !== 'minecart') c.one.addEffect('slowness', 20000, { amplifier: 255, showParticles: false });
    aim(c, player, { yaw: way > 0 ? 0 : 180, pitch: Math.round((Math.atan2(EYE - high / 2, c.far) * 180) / Math.PI) });
  }
  if (k === 5) {
    c.stood = Math.round((c.one.location.z - c.origin.z - 0.5 - way * c.far) * 1000) / 1000;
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
    // Off its cart before the next one comes, and nothing left out of reach of the sweep.
    c.player(player).getComponent('minecraft:riding')?.entityRidingOn?.getComponent('minecraft:rideable').ejectRiders();
    if (c.one.isValid) c.one.remove();
  }
});
