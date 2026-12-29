// Shared by the scenes of mounts (../mounts-bds-1.26.71.md). Played by `run.py`, which lays them over tools/bds-gametest.
import { attempt, round } from '../arena.js';

export const NONE = { read: () => {} };
export const spot = (a, e, n = 4) => {
  const { x, y, z } = e.location;
  const r = (v) => Math.round(v * 10 ** n) / 10 ** n;
  return [r(x - a.origin.x), r(y - a.origin.y), r(z - a.origin.z)];
};
export const value = (e, name) => attempt(() => e.getComponent(`minecraft:${name}`)?.currentValue ?? e.getComponent(`minecraft:${name}`)?.value);
export const has = (e, name) => Boolean(attempt(() => e.hasComponent(`minecraft:${name}`)));
export const riding = (player) => Boolean(attempt(() => player.getComponent('minecraft:riding')));
export const rider = (mount) => attempt(() => mount.getComponent('minecraft:rideable').getRiders().length) ?? 0;
export const board = (mount, player) => attempt(() => mount.getComponent('minecraft:rideable').addRider(player));
export const unseat = (mount) => attempt(() => mount.getComponent('minecraft:rideable').ejectRiders());
export const tame = (mount, player) => attempt(() => (mount.getComponent('minecraft:tamemount') ?? mount.getComponent('minecraft:tameable'))?.tameToPlayer?.(false, player));
// Every entity of a box as BDS would save it: `run.py` reads the structure out of the world and puts it beside the notes.
export const save = (a, name, low, high) => {
  a.run(`structure save "gt:${name}" ${a.text(low)} ${a.text(high)} true disk false`);
  a.note('saved', name);
};
// The saddle or harness goes on by a click, as a player does it.
export const equip = async (a, mount, player) => {
  if (mount.typeId === 'minecraft:skeleton_horse') return;
  a.hold(player, mount.typeId === 'minecraft:happy_ghast' ? 'white_harness' : 'saddle');
  await a.wait(2);
  a.note('equipped', player.interactWithEntity(mount));
  await a.wait(3);
};
export { attempt, round };
