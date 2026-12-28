// Dragons in the Overworld of a flat world: how high their ways are there. The rows are the Overworld's.
import { player, say, view, wait, round, attempt } from './main.js';
import { world } from '@minecraft/server';
import { shared } from './shared.js';

export function* scene() {
  const over = world.getDimension('overworld');
  view.on = false;
  player().teleport({ x: 0.5, y: 20, z: 40.5 }, { dimension: over });
  yield* wait(100);
  player().runCommand('fill -1 19 39 1 19 41 bedrock');
  player().teleport({ x: 0.5, y: 20, z: 40.5 }, { dimension: over });
  const herd = [];
  for (let i = 0; i < shared.more; i++) herd.push(over.spawnEntity('minecraft:ender_dragon', { x: 7 * i - 20, y: 0, z: 30 }));
  for (let t = 0; t < shared.ticks; t++) {
    herd.forEach((one, i) => {
      if (!one.isValid) return;
      const at = one.location;
      say('d', i, round(at.x, 1e5), round(at.y, 1e5), round(at.z, 1e5), round(one.getRotation().y, 1e5), 200, 0);
    });
    yield;
  }
}
