// A perched dragon and a player at each of `spots` who is put there once it sits: which way it turns, and whom it sees.
import { crystals, dragons, end, health, mark, player, run, stand, wait, say } from './main.js';
import { shared } from './shared.js';

export function* scene() {
  for (const one of crystals()) one.remove();
  for (let x = -24; x < 24; x += 12) for (let z = -24; z < 24; z += 12) run(`fill ${x} 70 ${z} ${x + 11} 76 ${z + 11} air`);
  for (let i = 0; i < (shared.more ?? 0); i++) end.spawnEntity('minecraft:ender_dragon', { x: 7 * i - 42, y: 100, z: 30 });
  run('fill -1 129 109 1 129 111 bedrock');
  const last = new Map();
  let k = 0;
  while (k < shared.spots.length) {
    stand(0.5, 130, 110.5);
    let one;
    while (!one) {
      for (const other of dragons()) {
        const at = other.location;
        const was = last.get(other.id);
        if (was && at.y < 72 && Math.hypot(at.x - was.x, at.y - was.y, at.z - was.z) < 1e-4) {
          if (!last.get(`${other.id} sat`)) { one = other; last.set(`${other.id} sat`, true); }
        } else last.set(`${other.id} sat`, false);
        last.set(other.id, at);
      }
      yield;
    }
    const [x, y, z] = shared.spots[k++];
    const [fx, fz] = [Math.floor(x), Math.floor(z)];
    run(`fill ${fx - 1} ${y - 1} ${fz - 1} ${fx + 1} ${y - 1} ${fz + 1} bedrock`);
    mark(`side ${x} ${y} ${z} ${one.id}`);
    for (let t = 0; t < shared.each; t++) {
      const at = player().location;
      if (Math.hypot(at.x - x, at.z - z) > 0.2 || Math.abs(at.y - y) > 0.7) stand(x, y, z);
      if (t % 10 === 0) { const h = health(player()); h.setCurrentValue(h.effectiveMax); }
      for (const other of dragons()) last.set(other.id, other.location);
      yield;
    }
    say('sideover');
  }
}
