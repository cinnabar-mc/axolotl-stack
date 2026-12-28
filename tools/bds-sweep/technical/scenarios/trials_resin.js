// B3: a creaking and its heart: resin for hits, what a comparator reads, how far it may go, and how it ends.
import { world } from '@minecraft/server';
import { PLAYERS, RULES, SPOTS, attempt, hold, options as four, place, r, stand, sweep, vec } from './trials.js';

export const options = { ...four, rules: [...RULES, 'domobspawning true'] };
const LOG = 'pale_oak_log';
const HEART = [0, 3, 0];
const HIT = 150;
const HITS = 8;
const BURST = HITS * HIT + 100;
const COMPARE = BURST + 260;
const FARS = [1, 1.6, 2.2, 3, 4, 4.4, 5, 6, 6.5, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 22, 24, 26, 28, 29, 30, 31, 31.9, 32.1, 33, 33.5];
const TETHER = COMPARE + FARS.length * 8 + 20;
const CHASE = TETHER + 5 * 80;
const BREAK = CHASE + 260;
const END = BREAK + 140;
export const scenarios = {};
PLAYERS.forEach((player, i) => {
  scenarios[`resin ${i}`] = {
    origin: [SPOTS[i][0], -60, SPOTS[i][1]],
    ticks: END,
    build(c) {
      sweep(c);
      stand(c, player, [0.5, 0, -7.5]);
      for (let y = 0; y < 7; y++) c.set([0, y, 0], y === 3 ? 'creaking_heart' : LOG, { pillar_axis: 'y' });
      // A comparator reads it, on a shelf.
      c.set([1, 2, 0], 'stone').set([2, 2, 0], 'stone').set([1, 3, 0], 'unpowered_comparator', { 'minecraft:cardinal_direction': 'west' }).set([2, 3, 0], 'redstone_wire');
    },
    each(c, t) {
      if (t % 10 === 0) c.dimension.getEntities({ location: c.at([0, 0, 0]), maxDistance: 70, excludeTypes: ['minecraft:player', 'minecraft:creaking'] }).forEach((e) => e.remove());
      const mine = c.dimension.getEntities({ location: c.at([0, 0, 0]), maxDistance: 70, type: 'minecraft:creaking' });
      const one = mine[0];
      const who = c.player(player);
      const clumps = () => {
        const found = [];
        for (let x = -3; x <= 3; x++) for (let y = 0; y <= 7; y++) for (let z = -3; z <= 3; z++) {
          const block = attempt(() => c.block([x, y, z]));
          if (block?.typeId === 'minecraft:resin_clump') found.push([x, y - 3, z, block.permutation.getState('multi_face_direction_bits')]);
        }
        return found;
      };
      const clear = () => clumps().forEach(([x, y, z]) => c.block([x, y + 3, z]).setType('minecraft:air'));
      const hit = () => one && attempt(() => one.applyDamage(1, { cause: 'entityAttack', damagingEntity: who }));
      // Where it stands to be hit: before its player.
      const fetch = () => {
        if (!one) return;
        hold(one);
        one.teleport(c.at([0.5, 0, -5]));
      };
      if (t < BURST - 100) {
        const k = t % HIT;
        if (k === 0) clear(), fetch();
        if (k === 20) c.done = [t, hit()], c.mark(`hit ${t}`);
        if (k >= 20 && k < 60) c.change('resin', clumps());
        if (k === 60) c.note('hit', { done: c.done?.[1], sway: attempt(() => one.getProperty('minecraft:creaking_swaying_ticks')), health: attempt(() => one.getComponent('minecraft:health').currentValue), resin: clumps() });
      } else if (t < COMPARE) {
        // Hits one after the other: from when the heart answers again.
        const k = t - BURST;
        if (k === -60) clear(), fetch();
        if (k >= 0 && k % 5 === 0) {
          const before = clumps().length;
          c.before = [k, before];
          hit();
        }
        if (k >= 0) c.change('resin', clumps().map((clump) => clump.join(' ')));
      } else if (t < TETHER) {
        const k = (t - COMPARE) % 8;
        const far = FARS[Math.floor((t - COMPARE) / 8)];
        if (far === undefined) return;
        if (k === 0 && one) {
          hold(one);
          // Its feet as far from the heart's middle.
          const flat = Math.sqrt(Math.max(0, far ** 2 - 3.5 ** 2));
          if (far < 3.5) one.teleport({ x: c.origin.x + 0.5, y: c.origin.y + 7, z: c.origin.z + 0.5 });
          else one.teleport({ x: c.origin.x + 0.5 + flat * Math.sin(i), y: c.origin.y, z: c.origin.z + 0.5 + flat * Math.cos(i) });
        }
        if (k === 7) {
          const at = one && vec(one.location, c.at(HEART)).map((v, a) => v - [0.5, 0.5, 0.5][a]);
          c.note('compares', [far, at ? r(Math.hypot(...at)) : null, attempt(() => c.block([2, 3, 0]).permutation.getState('redstone_signal'))]);
        }
      } else if (t < CHASE) {
        // How far off it ends.
        const k = (t - TETHER) % 80;
        const far = [33, 33.8, 34.2, 35, 40][Math.floor((t - TETHER) / 80)];
        if (k === 0 && one) {
          hold(one);
          const flat = Math.sqrt(far ** 2 - 3.5 ** 2);
          one.teleport({ x: c.origin.x + 0.5, y: c.origin.y, z: c.origin.z + 0.5 + flat });
          c.id = one.id;
          c.note('put', [far, one.getProperty('minecraft:creaking_state')]);
        }
        const same = mine.find((e) => e.id === c.id);
        if (k > 0) c.change('state', same ? same.getProperty('minecraft:creaking_state') : 'gone');
      } else if (t < BREAK) {
        // A player beyond its reach who looks away.
        const k = t - CHASE;
        if (k === 0) {
          place(c, player, [0.5, 0, 22.5], 0);
          if (one) one.removeEffect('slowness'), one.teleport({ x: c.origin.x + 0.5, y: c.origin.y, z: c.origin.z + 15.5 });
        }
        if (k === 4) place(c, player, [0.5, 0, 22.5], 180);
        if (k === 16) place(c, player, [0.5, 0, 36.5 + i], 0);
        if (one && k > 16) c.note('chases', [k, ...vec(one.location, c.origin), one.getProperty('minecraft:creaking_state')]);
      } else {
        const k = t - BREAK;
        if (k === 0) place(c, player, [0.5, 0, -7.5]);
        if (k === 40) {
          c.id = one?.id;
          c.mark('breaks');
          if (i % 2) c.run(`setblock ${c.text(HEART)} air destroy`);
          else c.set(HEART, 'air');
        }
        if (k > 40 && c.id) c.change('state', mine.some((e) => e.id === c.id) ? mine.find((e) => e.id === c.id).getProperty('minecraft:creaking_state') : 'gone');
      }
    },
  };
});
