// B3: jumps and walks of a breeze around a target nothing moves (its wind charges are taken away as they leave): to where it jumps
// for each way the target faces, over broken ground as well; and at what height it shoots at targets of other sizes.
import { world } from '@minecraft/server';
import { PLAYERS, SPOTS, hold, options as four, place, r, stand, sweep, vec } from './trials.js';

export const options = four;
const made = [];
world.afterEvents.entitySpawn.subscribe(({ entity }) => {
  if (entity.isValid && entity.typeId === 'minecraft:breeze_wind_charge_projectile') made.push({ one: entity, at: { ...entity.location }, v: { ...entity.getVelocity() } });
});
const LONG = 2400;
const TARGETS = [['iron_golem', 9], ['sneaking', 9], ['iron_golem', 6], ['crawling', 9]];
export const scenarios = {};
PLAYERS.forEach((player, i) => {
  const origin = [SPOTS[i][0], -60, SPOTS[i][1]];
  const yaw = [0, 90, 180, -45][i];
  // The fourth stands on a pillar, and the third among blocks and holes.
  const spot = [[0.5, 0, 0.5], [0.2, 0, 0.8], [0.5, 0, 0.5], [0.5, 4, 0.5]][i];
  const own = (c) => made.filter(({ at }) => Math.abs(at.x - c.origin.x) < 70);
  scenarios[`jumps ${i}`] = {
    origin,
    ticks: LONG,
    build(c) {
      sweep(c);
      stand(c, player, spot);
      if (i === 3) c.fill([0, 0, 0], [0, 3, 0], 'stone');
      if (i === 2) for (let x = -10; x <= 10; x++) for (let z = -10; z <= 10; z++) {
        const n = (x * 7 + z * 13 + 400) % 11;
        if (Math.hypot(x, z) > 1.5 && n < 5) c.fill([x, 0, z], [x, [0, 0, 1, 2, 3][n], z], 'stone');
      }
    },
    at: {
      20(c) {
        made.length = 0;
        c.one = c.dimension.spawnEntity('minecraft:breeze', c.at([0.5, i === 2 ? 5 : 0, 10.5]));
      },
      [LONG - 1]: (c) => sweep(c),
    },
    each(c, t) {
      if (t < 20 || t >= LONG - 1 || !c.one.isValid) return;
      place(c, player, spot, yaw);
      // Hurt for the last third: the jumps come sooner then.
      if (t > 1600 && t % 30 === 0) c.one.applyDamage(1, { cause: 'entityAttack' }), c.one.getComponent('minecraft:health').resetToMaxValue();
      c.note('b', [...vec(c.one.location, c.origin), ...vec(c.one.getVelocity()), r(c.one.getRotation().y, 10), c.one.isOnGround ? 1 : 0]);
      for (const shot of own(c)) {
        c.note('shot', [...vec(shot.at, c.one.location), ...vec(shot.v)]);
        made.splice(made.indexOf(shot), 1);
        shot.one.remove();
      }
    },
  };
  const [target, far] = TARGETS[i];
  scenarios[`at ${target}, ${far} blocks`] = {
    origin,
    shift: LONG + 20,
    ticks: 280,
    at: {
      0(c) {
        sweep(c);
        c.fill([-10, 0, -10], [10, 6, 10], 'air');
        c.fill([-1, 2, far - 1], [1, 2, far + 1], 'stone');
        stand(c, player, target === 'iron_golem' ? [0.5, 0, -30.5] : [0.5, 0, 0.5]);
        if (target === 'iron_golem') hold(c.dimension.spawnEntity('minecraft:iron_golem', c.at([0.5, 0, 0.5])));
        if (target === 'sneaking') c.order(player, 'sneak on');
        if (target === 'crawling') c.fill([-1, 1, -1], [1, 1, 1], 'glass').order(player, 'press startcrawling');
      },
      20(c) {
        made.length = 0;
        c.one = c.dimension.spawnEntity('minecraft:breeze', c.at([0.5, 0, 0.5 + far]));
        hold(c.one);
      },
      279(c) {
        sweep(c);
        c.order(player, 'sneak off');
      },
    },
    each(c, t) {
      for (const shot of t > 20 && t < 279 ? own(c) : []) {
        const aim = c.one.target;
        c.note('shot', { from: vec(shot.at, c.origin), v: vec(shot.v), target: aim ? [aim.typeId.slice(10), ...vec(aim.location, c.origin), r(aim.getHeadLocation().y - aim.location.y)] : null });
        made.splice(made.indexOf(shot), 1);
        shot.one.remove();
      }
    },
  };
});
