// Where an arrow meets a dragon and what it costs: one falls on (or flies at) every dragon each `every` ticks, a player's, from a
// place drawn along and across the dragon's look. Rows: `shot` n, dragon, along, across, up, kind; `at` n, x, y, z each tick; `over` n.
import { attempt, crystals, dragons, end, health, mark, number, player, round, run, stand, wait, say, three } from './main.js';
import { shared } from './shared.js';

const heading = (yaw) => [Math.sin((yaw * Math.PI) / 180), -Math.cos((yaw * Math.PI) / 180)];
export function* scene() {
  for (const one of crystals()) one.remove();
  const [px, py, pz] = shared.at ?? [0.5, 130, 100.5];
  run(`fill ${Math.floor(px) - 1} ${py - 1} ${Math.floor(pz) - 1} ${Math.floor(px) + 1} ${py - 1} ${Math.floor(pz) + 1} bedrock`);
  stand(px, py, pz);
  for (let i = 0; i < (shared.more ?? 0); i++) end.spawnEntity('minecraft:ender_dragon', { x: 14 * i - 42, y: 100, z: 30 });
  yield* wait(40);
  mark('arrows');
  const last = new Map();
  const flying = [];
  let n = 0;
  for (let t = 0; t < shared.ticks; t++) {
    for (const one of dragons()) {
      const me = number(one);
      const at = one.location;
      const was = last.get(one.id) ?? at;
      last.set(one.id, at);
      if ((t + me) % shared.every) continue;
      const still = Math.hypot(at.x - was.x, at.y - was.y, at.z - was.z) < 1e-4;
      if (health(one).currentValue < 150) health(one).setCurrentValue(200);
      const [hx, hz] = heading(one.getRotation().y);
      const along = Math.random() * 22 - 11;
      const side = Math.random() * 18 - 9;
      const speed = shared.speed ?? 3;
      const kind = shared.kinds[Math.floor(Math.random() * shared.kinds.length)];
      let up = 9;
      let from;
      let way;
      if (kind === 'down') {
        const ticks = 3;
        from = { x: at.x + hx * along - hz * side + (at.x - was.x) * ticks, y: at.y + up, z: at.z + hz * along + hx * side + (at.z - was.z) * ticks };
        way = { x: 0, y: -speed, z: 0 };
      } else if (kind === 'head') {
        // Slowly, from around where its head should be, any way.
        const draw = (wide) => (Math.random() - 0.5) * wide;
        const [out, off] = [6.5 + draw(8), draw(7)];
        up = 0.5 + draw(7);
        from = { x: at.x + hx * out - hz * off + (at.x - was.x) * 2, y: at.y + up + (at.y - was.y) * 2, z: at.z + hz * out + hx * off + (at.z - was.z) * 2 };
        way = { x: draw(3), y: draw(3), z: draw(3) };
      } else {
        // From the right side to the left, `up` over its feet.
        up = Math.random() * 7 - 2;
        const ticks = 4;
        from = { x: at.x + hx * along - hz * 12 + (at.x - was.x) * ticks, y: at.y + up + (at.y - was.y) * ticks, z: at.z + hz * along + hx * 12 + (at.z - was.z) * ticks };
        way = { x: hz * speed, y: 0, z: -hx * speed };
      }
      const arrow = attempt(() => end.spawnEntity('minecraft:arrow', from));
      if (!arrow) continue;
      const flight = arrow.getComponent('minecraft:projectile');
      flight.owner = player();
      flight.shoot(way, { uncertainty: 0 });
      say('shot', n, me, kind, round(along), kind === 'down' ? round(side) : round(up), still ? 1 : 0, ...three(from));
      flying.push([n++, arrow, t]);
    }
    for (let i = flying.length - 1; i >= 0; i--) {
      const [k, arrow, since] = flying[i];
      const at = arrow.isValid ? arrow.location : undefined;
      if (!at || t - since > 9) {
        say('over', k, at ? 1 : 0);
        if (at) arrow.remove();
        flying.splice(i, 1);
      } else say('at', k, ...three(at));
    }
    yield;
  }
}
