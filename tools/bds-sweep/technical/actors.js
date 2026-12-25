// What the groups that take every actor in turn share: how to make one, hold it still and follow it.
import { ItemStack } from '@minecraft/server';

// These fly off or break on the first block: they are made in the tick they are needed.
export const THROWN = ['egg', 'snowball', 'splash_potion', 'xp_bottle', 'wind_charge_projectile', 'fireworks_rocket', 'evocation_fang'];
const round = (n) => Math.round(n * 1e4) / 1e4;
export const make = (c, kind, { x, y, z }) => {
  // A script gets a minecart 0.35 lower than it asks, in the floor and through it; /summon does not (scenarios/cart_heights.js).
  const at = { x: c.origin.x + x, y: c.origin.y + y + (kind.includes('minecart') ? 0.36 : 0), z: c.origin.z + z };
  const one = kind === 'item' ? c.dimension.spawnItem(new ItemStack('minecraft:cobblestone', 1), at) : c.dimension.spawnEntity(`minecraft:${kind}`, at);
  // Items and lit TNT start with a hop to a random side.
  if (['item', 'tnt'].includes(kind)) one.clearVelocity();
  try {
    one.addEffect('slowness', 20000, { amplifier: 255, showParticles: false });
  } catch (error) {
    // Not everything has effects.
  }
  return one;
};
// The same, and never one that was born small (one in ten or twenty is), nor a slime of another size than the first asked for.
export const grown = (c, kind, at) => {
  let one = make(c, kind, at);
  for (let i = 0; i < 60 && one.isValid; i++) {
    const size = ['slime', 'magma_cube', 'sulfur_cube'].includes(kind) ? one.getComponent('minecraft:variant')?.value : undefined;
    if (!one.hasComponent('minecraft:is_baby') && (size === undefined || size === (kind === 'sulfur_cube' ? size : 2))) break;
    one.remove();
    one = make(c, kind, at);
  }
  // A trader does not come alone.
  if (kind === 'wandering_trader') c.dimension.getEntities({ type: 'minecraft:trader_llama', location: one.location, maxDistance: 4 }).forEach((e) => e.remove());
  const size = one.isValid && one.getComponent('minecraft:variant')?.value;
  if (['slime', 'magma_cube', 'sulfur_cube'].includes(kind)) c.note('size', size ?? null);
  return one;
};
// Back to where it stood, at rest, facing east: for what does not stay still under Slowness.
export const hold = (c, one, { x, y, z }) => {
  let lives = false;
  try {
    lives = one?.isValid && one.getComponent('minecraft:health') !== undefined;
  } catch (error) {
    // An item has none.
  }
  if (!lives || one.typeId === 'minecraft:armor_stand') return;
  one.teleport({ x: c.origin.x + x, y: c.origin.y + y, z: c.origin.z + z }, { rotation: { x: 0, y: -90 } });
  one.clearVelocity();
};
// Its feet from the cell's corner, and its health, whenever they change.
export const follow = (c, name, one) => {
  if (!one) return;
  if (!one.isValid) return void c.change(name, 'gone');
  const { x, y, z } = one.location;
  c.change(name, [round(x - c.origin.x), round(y - c.origin.y), round(z - c.origin.z)]);
  let health;
  try {
    health = one.getComponent('minecraft:health')?.currentValue;
  } catch (error) {
    // An item has none.
  }
  if (health !== undefined) c.change(`${name} health`, round(health));
};
