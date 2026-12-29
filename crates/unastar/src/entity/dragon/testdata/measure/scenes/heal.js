// How far a crystal heals: one stands at each of `places` in turn while hurt dragons fly and perch.
import { crystals, dragons, end, health, mark, player, run, stand, wait, say, three } from './main.js';
import { shared } from './shared.js';

export function* scene() {
  for (const one of crystals()) one.remove();
  run('fill -1 129 109 1 129 111 bedrock');
  stand(0.5, 130, 110.5);
  for (let i = 0; i < (shared.more ?? 0); i++) end.spawnEntity('minecraft:ender_dragon', { x: 14 * i - 42, y: 100, z: 30 });
  for (const [x, y, z] of shared.places) {
    for (const one of crystals()) one.remove();
    yield* wait(3);
    end.spawnEntity('minecraft:ender_crystal', { x, y, z });
    yield* wait(2);
    say('crystal', ...crystals().map((one) => three(one.location)));
    for (let t = 0; t < shared.each; t++) {
      if (t % 200 === 0) for (const one of dragons()) health(one).setCurrentValue(50);
      yield;
    }
  }
}
