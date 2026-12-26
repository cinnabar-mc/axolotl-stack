// What the scenarios beside this file share. Not a scenario file itself.
import { system, world } from '@minecraft/server';
import { attempt, round, short } from '../arena.js';

// Records the components of `entity` whose names match, whenever they change.
export const parts = (a, entity, label, wanted) => {
  const have = attempt(() => entity.getComponents().map((c) => short(c.typeId)).filter((id) => wanted.test(id)).sort().join(' '));
  if (have !== undefined) a.change(label, 'parts', have);
};
export const far = (p, q) => round(Math.hypot(p.x - q.x, p.z - q.z));
export const place = (a, entity, [x, y, z]) => entity.teleport(a.at([x, y, z]));
export const held = (entity) => attempt(() => {
  const item = entity.getComponent('minecraft:equippable')?.getEquipment('Mainhand');
  return item ? short(item.typeId) : null;
}) ?? null;
// A tamed grown `kind` of `player`, standing (`sit: false`) or as taming leaves it.
export const pet = async (a, kind, at, player, label = kind, sit = false) => {
  const mob = await a.grown(kind, at, { label });
  await a.wait(2);
  a.note(`${label} tamed`, mob.getComponent('minecraft:tameable').tame(player));
  await a.wait(2);
  if (!sit) {
    attempt(() => player.interactWithEntity(mob));
    await a.wait(2);
  }
  return mob;
};
// Seconds of chat are not needed: a scenario ends when nothing is `left` or `limit` ticks passed.
export const each = async (a, ticks, act) => {
  for (let i = 0; i < ticks; i++) {
    act(i);
    await a.wait(1);
  }
};
export { attempt, round, short, system, world };
