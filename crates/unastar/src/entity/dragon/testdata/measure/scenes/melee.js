// A real client strikes dragons with a sword, from places all around, at a point it looks at. `swing` n, dragon, eye, target, yaw, still; `took` n, points.
import { crystals, dragons, end, health, mark, number, order, player, round, run, wait, say, three } from './main.js';
import { ItemStack } from '@minecraft/server';
import { shared } from './shared.js';

export function* scene() {
  for (const one of crystals()) one.remove();
  for (let i = 0; i < (shared.more ?? 0); i++) end.spawnEntity('minecraft:ender_dragon', { x: 14 * i - 42, y: 100, z: 30 });
  const who = player();
  who.getComponent('minecraft:inventory').container.setItem(0, new ItemStack('minecraft:diamond_sword', 1));
  order('select 0');
  who.addEffect('levitation', 20000000, { amplifier: 0, showParticles: false });
  mark('melee');
  const rest = () => who.teleport({ x: 0.5, y: 100, z: 15.5 }, { dimension: end });
  let n = 0;
  for (let t = 0; t < shared.ticks; t++) {
    const perched = dragons().filter((one) => one.location.y < 72 && Math.hypot(one.location.x, one.location.z) < 1.2);
    if (!perched.length) { if (t % 20 === 0) rest(); yield; continue; }
    const one = perched[n % perched.length];
    const at = one.location;
    const yaw = (one.getRotation().y * Math.PI) / 180;
    const [hx, hz] = [Math.sin(yaw), -Math.cos(yaw)];
    const place = (along, side, up) => ({ x: at.x + hx * along - hz * side, y: at.y + up, z: at.z + hz * along + hx * side });
    const aim = [Math.random() * 20 - 10, Math.random() * 14 - 7, Math.random() * 4.5];
    const target = place(...aim);
    // Above or beside what it looks at, at most 2.6 blocks off.
    const turn = Math.random() * 2 * Math.PI;
    const rise = Math.random() * 1.4;
    const far = 2.6;
    const eye = { x: target.x + Math.cos(turn) * Math.cos(rise) * far, y: target.y + Math.sin(rise) * far, z: target.z + Math.sin(turn) * Math.cos(rise) * far };
    const [dx, dy, dz] = [target.x - eye.x, target.y - eye.y, target.z - eye.z];
    const look = [(Math.atan2(-dx, dz) * 180) / Math.PI, (-Math.atan2(dy, Math.hypot(dx, dz)) * 180) / Math.PI];
    who.teleport({ x: eye.x, y: eye.y - 1.62, z: eye.z }, { dimension: end, rotation: { x: look[1], y: look[0] } });
    health(who).setCurrentValue(health(who).effectiveMax);
    order(`look ${look[0].toFixed(2)} ${look[1].toFixed(2)}`);
    yield* wait(3);
    health(one).setCurrentValue(200);
    const e = who.getHeadLocation();
    say('swing', n, number(one), three(e), round(who.getRotation().y), round(who.getRotation().x), aim.map((q) => round(q)), ...three(one.location), round(one.getRotation().y));
    order(`attack-named ${one.id}`);
    for (let i = 0; i < 9; i++) {
      yield;
      if (one.isValid && health(one).currentValue < 200) break;
    }
    say('took', n, one.isValid ? round(200 - health(one).currentValue) : null);
    n++;
    yield* wait(8);
    t += 20;
  }
}
