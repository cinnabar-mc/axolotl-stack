// Short scenes one after the other, shared out over the eight players: each builds a few things around its player, does
// something at given ticks, and tells whatever changes.
import { ItemStack } from '@minecraft/server';
import { aim, options, shifts } from './clicks.js';

export { options };
export const round = (n) => Math.round(n * 1e3) / 1e3;
// One in twenty or ten is born small: a scene that did not ask for a young one gets a grown one.
export const spawnGrown = (c, kind, at) => {
  let one = c.dimension.spawnEntity(`minecraft:${kind}`, c.at(at));
  for (let i = 0; one.hasComponent('minecraft:is_baby') && i < 40; i++) {
    one.remove();
    one = c.dimension.spawnEntity(`minecraft:${kind}`, c.at(at));
  }
  return one;
};
export const spawn = (c, kind, x, z, { still = true, event } = {}) => {
  const one = event ? c.dimension.spawnEntity(`minecraft:${kind}`, c.at([x, 0, z]), { spawnEvent: event }) : spawnGrown(c, kind, [x, 0, z]);
  if (still) one.addEffect('slowness', 20000, { amplifier: 255, showParticles: false });
  c.mobs.push([`${kind} ${c.mobs.length}`, one]);
  return one;
};
// The first hotbar slots, the first of them in the hand.
export const hold = (c, player, ...items) => {
  const box = c.player(player).getComponent('minecraft:inventory').container;
  box.clearAll();
  items.forEach((item, slot) => {
    if (!item) return;
    const [name, amount = 1] = Array.isArray(item) ? item : [item];
    box.setItem(slot, new ItemStack(`minecraft:${name}`, amount));
  });
};
export const click = (tick, target, hit = false) => ({ [tick]: (c, player) => target(c) && c.order(player, `${hit ? 'attack' : 'interact'}-named ${target(c).id}`) });
// `scenes`: `{name, build(c, player), acts: {tick: f(c, player)}, watch(c, player, say)}`, `length` ticks each.
export const play = (group, scenes, length) => shifts(group, scenes, length, (c) => c.fill([-4, -1, -4], [4, -1, 7], 'stone'), (c, { name, build, acts = {}, watch }, k, player) => {
  if (k === 0) {
    c.fill([-4, 0, -4], [4, 3, 7], 'air');
    // Its own mobs are gone by now: what they left goes too.
    c.dimension.getEntities({ location: c.at([0, 0, 0]), maxDistance: 9, excludeTypes: ['minecraft:player'] }).forEach((e) => e.remove());
    c.mobs = [];
    c.found = [];
    c.last = {};
    c.run(`gamemode survival ${player}`, false);
    c.run(`tp ${player} ${c.at([0, 0, 0]).x + 0.5} ${c.origin.y} ${c.origin.z + 0.5}`, false);
    c.order(player, 'sneak off');
    aim(c, player, { yaw: 0, pitch: 25 });
  }
  if (k === 5) build(c, player);
  if (k > 6) {
    acts[k - 6]?.(c, player);
    // Only what changed.
    watch(c, player, (what, value) => {
      const text = JSON.stringify(value) ?? 'null';
      if (c.last[what] !== text) c.found.push([k - 6, what, value]);
      c.last[what] = text;
    });
  }
  if (k === length - 1) {
    c.note(name, c.found);
    c.mobs.forEach(([, e]) => e.isValid && e.remove());
  }
});
