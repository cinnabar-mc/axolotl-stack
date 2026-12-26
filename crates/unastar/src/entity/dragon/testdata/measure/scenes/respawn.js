// The first dragon dies, four crystals call another; in `runs` ({ hit: tick, how } or { away: [from, to] } or {}) one crystal is broken or
// the player is elsewhere meanwhile. Read every tick: the portal, the towers' tops, crystals and dragons.
import { attempt, crystals, dragons, end, mark, order, player, run, say, stand, three, wait, number } from './main.js';
import { world } from '@minecraft/server';
import { shared } from './shared.js';

const at = (x, y, z) => attempt(() => end.getBlock({ x, y, z })?.typeId.slice(10)) ?? 'unloaded';
const change = (() => {
  const last = new Map();
  return (key, value) => { const text = JSON.stringify(value); if (last.get(key) !== text) { last.set(key, text); say('is', key, value); } };
})();
let tops = [];
const read = () => {
  change('portal', at(1, 66, 0));
  change('egg', at(0, 70, 0));
  change('dragons', dragons().map((one) => [number(one), ...three(one.location)].slice(0, 1)));
  change('crystals', crystals().map((one) => number(one)).sort((a, b) => a - b));
  tops.forEach(([x, y, z], i) => change(`tower ${i}`, [at(x, y - 1, z), at(x, y, z), at(x, y - 6, z)]));
};
const go = function* (ticks, each) { for (let t = 0; t < ticks; t++) { read(); each?.(t); yield; } };

export function* scene() {
  const who = player();
  tops = crystals().map((one) => [Math.floor(one.location.x), Math.floor(one.location.y), Math.floor(one.location.z)]);
  say('tops', tops);
  run('fill 6 65 6 8 65 8 bedrock');
  stand(0.5, 71, 0.5);
  yield* wait(10);
  for (const [i, one] of shared.runs.entries()) {
    mark(`run ${i} ${JSON.stringify(one).replaceAll(' ', '')}`);
    dragons().forEach((other) => other.kill());
    yield* go(230);
    say('dead');
    run('clear @a');
    run('give @a end_crystal 16');
    yield* go(20);
    order('select 0');
    yield* go(10);
    for (const [x, z] of [[3, 0], [-3, 0], [0, 3], [0, -3]]) {
      run(`fill ${x * 2 - 1} 66 ${z * 2 - 1} ${x * 2 + 1} 66 ${z * 2 + 1} bedrock keep`);
      stand(x * 2 + 0.5, 67, z * 2 + 0.5, { x: x + 0.5, y: 66.5, z: z + 0.5 });
      yield* go(50);
      order(`use-on ${x} 66 ${z} 1`);
      yield* go(x || z > 0 ? 20 : 2);
      say('clicked', x, z, crystals().length);
    }
    say('placed', crystals().map((other) => [number(other), ...three(other.location)]));
    stand(20.5, 90, 20.5);
    run('fill 19 89 19 21 89 21 bedrock');
    yield* go(one.ticks ?? 640, (t) => {
      if (t === one.hit) {
        const near = crystals().filter((other) => Math.abs(other.location.y - 67) < 1.5 && Math.hypot(other.location.x, other.location.z) < 5)[0];
        say('break', near && number(near), one.how);
        if (one.how === 'kill') near?.kill();
        else if (one.how === 'remove') near?.remove();
        else near?.applyDamage(1, { cause: 'entityAttack', damagingEntity: who });
      }
      if (one.away && t === one.away[0]) { say('leaves'); who.teleport({ x: 0.5, y: -60, z: 0.5 }, { dimension: world.getDimension('overworld') }); }
      if (one.away && t === one.away[1]) { say('returns'); stand(20.5, 90, 20.5); }
      if (!one.away && t % 40 === 0) stand(20.5, 90, 20.5);
    });
    for (const other of crystals()) if (other.location.y < 69) other.remove();
    if (!dragons().length) say('no dragon');
  }
}
