// What the block placing groups share: eight survival players, each with a place of their own, who click with a fresh
// stack every few ticks, and what the click changed.
import { ItemStack } from '@minecraft/server';

export const PLAYERS = ['BDSSweep', 'Placer1', 'Placer2', 'Placer3', 'Placer4', 'Placer5', 'Placer6', 'Placer7'];
export const PLACES = PLAYERS.map((_, i) => [8 + 20 * (i % 4), 8 + 20 * Math.floor(i / 4)]);
export const options = { players: PLAYERS, stand: PLACES.map(([x, z]) => [x + 0.5, -60, z + 0.5, 0, 0]), settle: 40 };
// 0 down, 1 up, 2 north, 3 south, 4 west, 5 east.
export const SIDE = [[0, -1, 0], [0, 1, 0], [0, 0, -1], [0, 0, 1], [-1, 0, 0], [1, 0, 0]];
export const near = (at, reach = 1) => {
  const cells = [];
  for (let x = -reach; x <= reach; x++) for (let y = -1; y <= 1; y++) for (let z = -reach; z <= reach; z++) cells.push([at[0] + x, at[1] + y, at[2] + z]);
  return cells;
};
export const beside = (at, face) => at.map((v, axis) => v + SIDE[face][axis]);
export const ready = (c, player) => {
  c.run(`gamemode survival ${player}`);
  c.run(`effect ${player} resistance infinite 255 true`);
  c.order(player, 'select 0');
};
const hand = (c, player) => c.player(player).getComponent('minecraft:inventory').container;
// A fresh stack of the item in the player's only used slot; the error text when the game has no such item.
export const give = (c, player, item, count = 2) => {
  const box = hand(c, player);
  box.clearAll();
  c.had = 0;
  try {
    box.setItem(0, new ItemStack(item, Math.min(count, new ItemStack(item, 1).maxAmount)));
  } catch (error) {
    return `${error}`.slice(0, 80);
  }
  c.had = count && box.getItem(0).amount;
  return undefined;
};
export const taken = (c, player) => c.had - (hand(c, player).getItem(0)?.amount ?? 0);
// BDS reads the look from the last input before the click: aim two ticks ahead.
export const aim = (c, player, { yaw = 0, pitch = 0 }) => c.order(player, `look ${yaw} ${pitch}`);
export const click = (c, player, { on, face, point }) =>
  c.order(player, point ? `use-at ${c.text(on)} ${face} ${point.join(' ')}` : `use-on ${c.text(on)} ${face}`);
const strays = (c, all) => c.dimension.getEntities({ families: ['mob'], excludeFamilies: ['inanimate'], excludeTypes: ['minecraft:player'] })
  // Those beside a player are its scene's own.
  .filter(({ location: { x, z } }) => all || PLACES.every(([px, pz]) => Math.abs(x - px) > 9 || Math.abs(z - pz) > 17));
// `items` shared out over the players: `each(cell, item, tick, player)` for `length` ticks an item.
export const shifts = (name, items, length, build, each) => Object.fromEntries(PLAYERS.map((player, i) => {
  const own = items.filter((_, n) => n % PLAYERS.length === i);
  return [`${name} ${i}`, {
    origin: [PLACES[i][0], -60, PLACES[i][1]],
    ticks: own.length * length + 5,
    build(c) {
      build(c);
      ready(c, player);
    },
    each(c, t) {
      // The animals of a new world walk into the cells, and nothing is placed where one stands.
      if (i === 0) strays(c, t === 0).forEach((e) => e.remove());
      if (t < own.length * length) each(c, own[Math.floor(t / length)], t % length, player);
    },
  }];
}));
export const actors = (c) => c.dimension.getEntities({ location: c.at([0, 0, 0]), maxDistance: 9, excludeTypes: ['minecraft:player'] });
export const sweep = (c) => actors(c).forEach((e) => e.remove());
