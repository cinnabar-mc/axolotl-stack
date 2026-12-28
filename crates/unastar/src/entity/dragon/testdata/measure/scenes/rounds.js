// Dragons at their rounds with so many crystals: the fight's own and `more` summoned ones.
import { crystals, end, mark, run, stand, wait, say, dragons } from './main.js';
import { shared } from './shared.js';

export function* scene() {
  const [x, y, z] = shared.at ?? [0.5, 130, 60.5];
  run(`fill ${Math.floor(x) - 1} ${y - 1} ${Math.floor(z) - 1} ${Math.floor(x) + 1} ${y - 1} ${Math.floor(z) + 1} bedrock`);
  stand(x, y, z);
  for (const one of crystals().slice(shared.crystals)) one.remove();
  for (let i = 0; i < (shared.more ?? 0); i++) end.spawnEntity('minecraft:ender_dragon', { x: 14 * i - 42, y: 100, z: 30 });
  yield* wait(5);
  say('crystals', crystals().length, dragons().length);
  mark('rounds');
  yield* wait(shared.ticks);
}
