// B3: what a breeze does beside a still survival player: every tick of its body in the open (jumps, walks, shots), and its
// shots from under a roof too low to jump, at set distances and heights, on normal, easy and hard.
import { world } from '@minecraft/server';
import { PLAYERS, SPOTS, attempt, hold, options as four, place, r, stand, sweep, vec } from './trials.js';

export const options = four;
const made = [];
world.afterEvents.entitySpawn.subscribe(({ entity }) => {
  if (entity.isValid && entity.typeId === 'minecraft:breeze_wind_charge_projectile') made.push({ one: entity, at: { ...entity.location }, v: { ...entity.getVelocity() } });
});
const FREE = 2400;
// Rounds under the roof: [blocks off, blocks the player is over (or under) it, difficulty, ticks].
const ROUNDS = [
  [[4, 0, 'normal', 300], [8, 3, 'normal', 300], [8, 0, 'easy', 1200]],
  [[8, 0, 'normal', 300], [6, 6, 'normal', 300], [12, 0, 'easy', 1200]],
  [[12, 0, 'normal', 300], [2, 0, 'normal', 300], [4, 0, 'easy', 1200]],
  [[15, 0, 'normal', 300], [17, 0, 'normal', 300], [15, 0, 'easy', 1200]],
];
export const scenarios = {};
PLAYERS.forEach((player, i) => {
  const origin = [SPOTS[i][0], -60, SPOTS[i][1]];
  const own = (c) => made.filter(({ at }) => Math.abs(at.x - c.origin.x) < 70);
  scenarios[`free ${i}`] = {
    origin,
    ticks: FREE,
    build(c) {
      sweep(c);
      stand(c, player);
    },
    at: {
      20(c) {
        made.length = 0;
        c.mark('start');
        c.one = c.dimension.spawnEntity('minecraft:breeze', c.at([0.5, 0, 10.5]));
      },
      [FREE - 1]: (c) => sweep(c),
    },
    each(c, t) {
      if (t < 20 || t >= FREE - 1 || !c.one.isValid) return;
      const who = c.player(player);
      // Bursts push it off: it comes back.
      if (t % 20 === 0) place(c, player, [0.5, 0, 0.5], (t / 20) % 2 ? 0 : 90 * i);
      if (t % 200 === 0) c.mark(`t${t}`);
      c.note('b', [...vec(c.one.location, c.origin), ...vec(c.one.getVelocity()), r(c.one.getRotation().y, 10), r(attempt(() => c.one.getHeadLocation().y - c.one.location.y) ?? 0), c.one.isOnGround ? 1 : 0, r(who.location.x - c.origin.x, 100), r(who.location.y - c.origin.y, 100), r(who.location.z - c.origin.z, 100), r(who.getRotation().y, 10)]);
      for (const shot of own(c)) {
        c.note('shot', [...vec(shot.at, c.one.location), ...vec(shot.v)]);
        made.splice(made.indexOf(shot), 1);
      }
    },
  };
  let shift = FREE + 20;
  for (const [far, up, difficulty, ticks] of ROUNDS[i]) {
    scenarios[`roofed ${far} off, ${up} up, ${difficulty}`] = {
      origin,
      shift,
      ticks,
      at: {
        0(c) {
          c.run(`difficulty ${difficulty}`, false);
          sweep(c);
          stand(c, player, [0.5, up, 0.5]);
          c.fill([-2, 0, -2], [2, 12, 2], 'air');
          if (up) c.fill([0, 0, 0], [0, up - 1, 0], 'stone');
          c.fill([-1, 2, far - 1], [1, 2, far + 1], 'stone');
          c.mark(`${far} ${up} ${difficulty}`);
        },
        10(c) {
          place(c, player, [0.5, up, 0.5]);
          made.length = 0;
          c.one = c.dimension.spawnEntity('minecraft:breeze', c.at([0.5, 0, 0.5 + far]));
          hold(c.one);
        },
        [ticks - 1](c) {
          sweep(c);
          c.fill([-1, 0, far - 1], [1, 2, far + 1], 'air');
        },
      },
      each(c, t) {
        if (t < 11 || t >= ticks - 1 || !c.one.isValid) return;
        const who = c.player(player);
        if (t % 10 === 0) place(c, player, [0.5, up, 0.5]);
        for (const shot of own(c)) {
          c.note('shot', { from: vec(shot.at, c.origin), v: vec(shot.v), breeze: [...vec(c.one.location, c.origin), r(c.one.getRotation().y, 10)], player: vec(who.location, c.origin) });
          made.splice(made.indexOf(shot), 1);
          (c.flying ??= []).push([t, shot.one]);
        }
        // How it flies, for a few ticks; then it is taken away before it reaches the player.
        c.flying = (c.flying ?? []).filter(([since, one]) => {
          if (!one.isValid) return false;
          if (t - since < 4 && far > 5) c.note('flies', [t - since, ...vec(one.location, c.origin), ...vec(one.getVelocity())]);
          if (t - since >= Math.max(1, (far - 3) / 0.7) || t - since > 12) return one.remove();
          return true;
        });
      },
    };
    shift += ticks + 10;
  }
});
