// How much a perched dragon bears: every perched one is struck for `hits[k]` points (the k-th of its perches) every eleven ticks until it leaves.
import { crystals, dragons, end, health, mark, number, player, round, run, stand, wait, say } from './main.js';
import { shared } from './shared.js';

export function* scene() {
  for (const one of crystals()) one.remove();
  run('fill -1 69 12 1 69 14 bedrock');
  run('fill -1 70 12 1 73 14 air');
  stand(0.5, 70, 13.5);
  for (let i = 0; i < (shared.more ?? 0); i++) end.spawnEntity('minecraft:ender_dragon', { x: 14 * i - 42, y: 100, z: 30 });
  mark('leave');
  const states = new Map();
  let next = 0;
  for (let t = 0; t < shared.ticks; t++) {
    const at0 = player().location;
    if (Math.hypot(at0.x - 0.5, at0.z - 13.5) > 0.4) stand(0.5, 70, 13.5);
    for (const one of dragons()) {
      const at = one.location;
      const s = states.get(one.id) ?? { at, still: 0 };
      const still = Math.hypot(at.x - s.at.x, at.y - s.at.y, at.z - s.at.z) < 1e-4 && at.y < 72;
      if (still && s.still === 0) { s.lost = 0; s.n = 0; s.hit = shared.hits[next++ % shared.hits.length]; health(one).setCurrentValue(200); }
      if (still) {
        s.still++;
        if (s.still > 3 && s.still % 11 === 0) {
          const before = health(one).currentValue;
          const took = one.applyDamage(s.hit, { cause: shared.cause ?? 'entityAttack', damagingEntity: player() });
          s.lost += before - health(one).currentValue;
          s.n++;
          say('struck', number(one), s.hit, s.n, round(before - health(one).currentValue), round(s.lost), took, s.still);
          if (health(one).currentValue < 60) health(one).setCurrentValue(200);
        }
      } else if (s.still) { say('left', number(one), s.hit, s.n, round(s.lost), s.still); s.still = 0; }
      s.at = at;
      states.set(one.id, s);
    }
    yield;
  }
}
