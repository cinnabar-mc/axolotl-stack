// What the `shulkers_*` groups share. A creative observer hears everything; it gets one mark a tick, so that each
// packet it was sent is known to belong to one tick of the script.
import { world } from '@minecraft/server';
export const EYE = 'BDSSweep';
export const r = (n, by = 1e4) => Math.round(n * by) / by;
export const vec = ({ x, y, z }, o = { x: 0, y: 0, z: 0 }) => [r(x - o.x), r(y - o.y), r(z - o.z)];
export const attempt = (f) => { try { return f(); } catch (error) { return undefined; } };
export const RULES = ['dofiretick false', 'naturalregeneration false', 'mobgriefing true'];
export const tick = (c, t) => c.run(`tellraw ${EYE} {"rawtext":[{"text":"bds-sweep:mark t${t} ;"}]}`, false);
export const clean = (c, far = 90) => c.dimension.getEntities({ location: c.at([0, 0, 0]), maxDistance: far, excludeTypes: ['minecraft:player'] }).forEach((e) => e.remove());
export const watch = (c, mode = 'creative') => c.run(`gamemode ${mode} ${EYE}`, false);
export const shulker = (c, at, event) => c.dimension.spawnEntity('minecraft:shulker', c.at([at[0] + 0.5, at[1], at[2] + 0.5]), event ? { spawnEvent: event } : undefined);
export const hurts = [];
world.afterEvents.entityHurt.subscribe(({ hurtEntity, damage, damageSource: { cause, damagingEntity, damagingProjectile } }) =>
  hurts.push([hurtEntity.id, attempt(() => hurtEntity.typeId.slice(10)), r(damage), cause, attempt(() => damagingEntity?.id) ?? '', attempt(() => damagingProjectile?.typeId.slice(10)) ?? '']));
export const born = [];
world.afterEvents.entitySpawn.subscribe(({ entity, cause }) => attempt(() => entity.isValid && born.push([entity, cause])));
// Shulker bullets, tridents and the like nobody may summon: they come out of a structure of the runner's (`extras`, `actors`), in the middle of a cell, and are put where they belong.
export const loose = (c, kind, at) => {
  const cell = at.map(Math.floor);
  const all = () => c.dimension.getEntities({ location: c.at(at), maxDistance: 4, type: `minecraft:${kind}` });
  const known = new Set(all().map((e) => e.id));
  c.run(`structure load tech:${kind} ${c.text(cell)}`, false);
  const one = all().find((e) => !known.has(e.id));
  if (one) one.teleport(c.at(at)); else c.errors.push(`t=${c.t} no ${kind}`);
  return one;
};
