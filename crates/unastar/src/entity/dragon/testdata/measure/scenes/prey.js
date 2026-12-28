// What dragons do about a player at each of `spots` ([x, y, z] of the feet), `each` ticks a spot. `crystals` stay.
import { crystals, dragons, end, health, mark, player, run, stand, wait, say } from './main.js';
import { shared } from './shared.js';

export function* scene() {
  for (const one of crystals().slice(shared.crystals)) one.remove();
  for (let i = 0; i < (shared.more ?? 0); i++) end.spawnEntity('minecraft:ender_dragon', { x: 7 * (i % 12) - 42, y: 100 + 8 * Math.floor(i / 12), z: 30 });
  for (const [x, z] of [[40, 0], [28, 28], [0, 40], [-28, 28], [-40, 0], [-28, -28], [0, -40], [28, -28], [20, 0], [0, 20], [-20, 0], [0, -20], [0, 0]])
    say('top', x, z, end.getTopmostBlock({ x, z })?.location.y, end.getTopmostBlock({ x, z })?.typeId.slice(10));
  for (const [x, y, z] of shared.spots) {
    const [fx, fy, fz] = [Math.floor(x), y, Math.floor(z)];
    run(`fill ${fx - 1} ${fy} ${fz - 1} ${fx + 1} ${fy + 3} ${fz + 1} air`);
    run(`fill ${fx - 1} ${fy - 1} ${fz - 1} ${fx + 1} ${fy - 1} ${fz + 1} bedrock`);
    stand(x, y, z);
    yield* wait(5);
    mark(`spot ${x} ${y} ${z}`);
    for (let t = 0; t < shared.each; t++) {
      const who = player();
      const at = who.location;
      if (Math.hypot(at.x - x, at.z - z) > 0.3 || Math.abs(at.y - y) > 1.5) { say('moved', at.x - x, at.y - y, at.z - z); stand(x, y, z); }
      if (t % 40 === 0) { const h = health(who); h.setCurrentValue(h.effectiveMax); }
      if (t % 100 === 0) for (const one of dragons()) health(one).setCurrentValue(200);
      yield;
    }
  }
}
