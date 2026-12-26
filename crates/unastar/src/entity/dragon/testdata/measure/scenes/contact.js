// What a dragon does to whom it touches: cows on a grid around a perched one, and cows put into the way of flying ones. A cow is
// read the tick after it was put there: `cow` kind, dragon, dx, dy, dz (from the dragon's feet), its motion, health lost.
import { attempt, crystals, dragons, end, health, mark, number, player, round, run, stand, wait, say } from './main.js';
import { shared } from './shared.js';

export function* scene() {
  for (const one of crystals()) one.remove();
  run('fill -1 129 109 1 129 111 bedrock');
  stand(0.5, 130, 110.5);
  for (let i = 0; i < (shared.more ?? 0); i++) end.spawnEntity('minecraft:ender_dragon', { x: 14 * i - 42, y: 100, z: 30 });
  for (let x = -18; x <= 18; x += 12) for (let z = -18; z <= 18; z += 12) run(`fill ${x - 6} 70 ${z - 6} ${x + 5} 76 ${z + 5} air`);
  for (let x = -18; x <= 18; x += 12) for (let z = -18; z <= 18; z += 12) run(`fill ${x - 6} 69 ${z - 6} ${x + 5} 69 ${z + 5} bedrock`);
  yield* wait(20);
  run('fill 56 118 -4 64 118 4 bedrock');
  const herd = [];
  for (let i = 0; i < shared.cows; i++) {
    const cow = end.spawnEntity(shared.kind ?? 'minecraft:cow', { x: 60.5, y: 119, z: 0.5 }, { initialPersistence: true });
    cow.addEffect('slowness', 20000000, { amplifier: 255, showParticles: false });
    cow.addEffect('fire_resistance', 20000000, { amplifier: 1, showParticles: false });
    herd.push(cow);
  }
  yield* wait(20);
  say('herd', herd.filter((cow) => cow.isValid).length, herd[0].isValid && [herd[0].location.x, herd[0].location.y]);
  const last = new Map();
  mark('contact');
  let offset = 0;
  for (let t = 0; t < shared.ticks; t++) {
    const all = dragons();
    const states = all.map((one) => {
      const at = one.location;
      const was = last.get(one.id) ?? at;
      last.set(one.id, at);
      return { one, at, was, still: Math.hypot(at.x - was.x, at.y - was.y, at.z - was.z) < 1e-4 && at.y < 72 };
    });
    if (t % shared.every === 0) {
      const chosen = shared.when === 'perched' ? states.filter(({ still }) => still) : states.filter(({ still, at }) => !still && at.y > 73);
      if (chosen.length) {
        const placed = [];
        herd.forEach((cow, i) => {
          const { one, at, was } = chosen[i % chosen.length];
          const [dx, dy, dz] = [Math.random() * 26 - 13, shared.when === 'perched' ? 70 - at.y : Math.random() * 10 - 4, Math.random() * 26 - 13];
          const to = { x: at.x + dx, y: at.y + dy, z: at.z + dz };
          try {
            health(cow).setCurrentValue(10);
            cow.teleport(to);
            cow.clearVelocity();
          } catch (error) {
            if (i === 0) say('error', `${error}`, cow.isValid);
            return;
          }
          placed.push([cow, one, to]);
        });
        const before = new Map(all.map((one) => [one.id, one.location]));
        yield;
        t++;
        for (const [cow, one, to] of placed) {
          if (!cow.isValid || !one.isValid) continue;
          const v = cow.getVelocity();
          const left = health(cow).currentValue;
          const at = one.location;
          say('cow', number(one), round(to.x - at.x), round(to.y - at.y), round(to.z - at.z), round(v.x, 1e4), round(v.y, 1e4), round(v.z, 1e4), round(10 - left, 100), round(one.getRotation().y, 10), round(cow.location.x - to.x), round(cow.location.y - to.y), round(cow.location.z - to.z));
          attempt(() => { cow.teleport({ x: 60.5, y: 119, z: 0.5 }); cow.clearVelocity(); });
        }
      }
    }
    yield;
  }
}
