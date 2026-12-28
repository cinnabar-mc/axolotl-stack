// A crystal of a tower is broken in the player's name while dragons fly their rounds: does one turn on them? The player is behind a tower or in
// sight, within 64 blocks of the perch or beyond (`at`); the same is read when nobody did it.
import { crystals, dragons, end, mark, player, run, say, stand, wait } from './main.js';
import { shared } from './shared.js';

export function* scene() {
  for (let i = 0; i < shared.more; i++) end.spawnEntity('minecraft:ender_dragon', { x: 14 * i - 42, y: 100, z: 30 });
  const [x, y, z] = shared.at;
  run(`fill ${Math.floor(x) - 1} ${y - 1} ${Math.floor(z) - 1} ${Math.floor(x) + 1} ${y - 1} ${Math.floor(z) + 1} bedrock`);
  stand(x, y, z);
  mark('provoke');
  yield* wait(shared.first ?? 300);
  for (let k = 0; k < 9; k++) {
    const one = crystals()[0];
    if (!one) break;
    const named = k % 2 === 0;
    say('break', k, named ? 1 : 0);
    one.applyDamage(1, named ? { cause: 'entityAttack', damagingEntity: player() } : { cause: 'entityAttack' });
    for (let t = 0; t < (shared.gap ?? 160); t++) { if (t % 20 === 0) stand(x, y, z); yield; }
  }
  say('dragons', dragons().length);
}
