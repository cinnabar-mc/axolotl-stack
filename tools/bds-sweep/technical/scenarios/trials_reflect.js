// B3: projectiles shot at a breeze that can neither walk nor jump: how each comes back (every tick of its flight, its owner), and
// whom it hits then. A player casts a fishing rod and throws an ender pearl of its own as well.
import { world } from '@minecraft/server';
import { give } from './clicks.js';
import { shared } from './shared.js';
import { PLAYERS, SPOTS, attempt, hold, options as four, place, r, stand, sweep, vec } from './trials.js';

export const options = { ...four, rules: [...four.rules, 'projectilescanbreakblocks false'] };
const KINDS = ['arrow', 'thrown_trident', 'snowball', 'ender_pearl', 'fireworks_rocket', 'egg', 'xp_bottle', 'splash_potion', 'lingering_potion',
  'small_fireball', 'fireball', 'wither_skull', 'wither_skull_dangerous', 'dragon_fireball', 'shulker_bullet', 'llama_spit', 'wind_charge_projectile', 'breeze_wind_charge_projectile'];
const LENGTH = 60;
// The breeze leaves this many ticks after the bounce: what it holds flies on.
const LEAVES = [2, 12, 25];
const OFF = 8;
// By the player's own hand: item, how long it is used, and the actor that comes of it.
const HANDS = [['ender_pearl', 0, 'ender_pearl'], ['snowball', 0, 'snowball'], ['fishing_rod', 0, 'fishing_hook'], ['wind_charge', 0, 'wind_charge_projectile'], ['trident', 25, 'thrown_trident'], ['bow', 25, 'arrow']];
const hurts = [];
world.afterEvents.entityHurt.subscribe(({ hurtEntity, damage, damageSource: { cause, damagingEntity, damagingProjectile } }) =>
  hurts.push([{ ...hurtEntity.location }, hurtEntity.typeId.slice(10), r(damage), cause, attempt(() => damagingEntity?.typeId.slice(10)) ?? '', attempt(() => damagingProjectile?.typeId.slice(10)) ?? '']));
const born = [];
world.afterEvents.entitySpawn.subscribe(({ entity }) => entity.isValid && born.push(entity));
const byHand = [...HANDS, ...HANDS, ...HANDS].map(([item, use, kind], n) => ({ kind, item, use, leaves: LEAVES[Math.floor(n / HANDS.length)] }));
// Three blocks off, so that what comes back can reach who shot it.
const near = ['snowball', 'arrow', 'ender_pearl', 'egg', 'thrown_trident', 'snowball', 'arrow', 'egg'].map((kind) => ({ kind, speed: 1.5, leaves: 0, off: 3 }));
const rounds = PLAYERS.map((_, i) => (shared.part === 'hands' ? [...byHand, ...[0, 1, 2, 3].map(() => ({ kind: 'fireworks_rocket', item: 'crossbow', use: 32, leaves: 2 })), ...near] : [
  // Everything the script shoots, at three speeds, from the player's place and as the player's.
  ...[...KINDS, ...KINDS, ...KINDS].map((kind, n) => ({ kind, speed: [1, 0.7, 1.5][Math.floor(n / KINDS.length)], leaves: LEAVES[Math.floor(n / KINDS.length)] })),
  // Out of a dispenser at once: a rocket is shot like nothing else here.
  ...['fireworks_rocket', 'arrow', 'fireworks_rocket', 'fireworks_rocket'].map((kind) => ({ kind, dispensed: true, leaves: 6 })),
]).filter((_, n) => n % PLAYERS.length === i));
export const scenarios = {};
PLAYERS.forEach((player, i) => {
  const own = rounds[i];
  scenarios[`reflect ${i}`] = {
    origin: [SPOTS[i][0], -60, SPOTS[i][1]],
    ticks: own.length * LENGTH + 5,
    build(c) {
      sweep(c);
      stand(c, player);
    },
    each(c, t) {
      const round = own[Math.floor(t / LENGTH)];
      const k = t % LENGTH;
      if (!round) return;
      const { kind, speed, item, use, leaves, dispensed, off = OFF } = round;
      if (k === 0) {
        sweep(c);
        c.fill([-1, 2, 1], [1, 2, OFF + 1], 'air').fill([-1, 2, off - 1], [1, 2, off + 1], 'stone');
        stand(c, player);
        if (item) give(c, player, `minecraft:${item}`, 1);
        if (item === 'bow') c.run(`give ${player} arrow 4`, false);
        if (item === 'crossbow') c.run(`replaceitem entity ${player} slot.weapon.offhand 0 firework_rocket 4`, false);
        else c.run(`replaceitem entity ${player} slot.weapon.offhand 0 air`, false);
        c.met = undefined;
        c.one = c.dimension.spawnEntity('minecraft:breeze', c.at([0.5, 0, 0.5 + off]));
        c.one.addEffect('weakness', 20000, { amplifier: 10, showParticles: false });
        hold(c.one);
        c.shot = undefined;
        c.path = [];
        c.told = [];
        c.owner = undefined;
      }
      // It should not shoot by itself: only its place matters.
      if (k === 3) place(c, player, [0.5, 0, 0.5], 0, 0);
      if (k === 2) c.order(player, 'resync');
      if (k === 4 && dispensed) {
        c.set([0, 0, 2], 'stone').set([0, 1, 2], 'dispenser', { facing_direction: 3 });
        c.put([0, 1, 2], 0, kind === 'fireworks_rocket' ? 'firework_rocket' : kind, 1);
      }
      if (k === 6 && dispensed) c.set([0, 1, 1], 'redstone_block');
      if (k === LENGTH - 1 && dispensed) c.fill([0, 0, 1], [0, 1, 2], 'air');
      // Its own shots would hit the player: they are taken away.
      for (const e of born) if (e.isValid && e.typeId === 'minecraft:breeze_wind_charge_projectile' && e !== c.shot && Math.abs(e.location.x - c.origin.x) < 40) e.remove();
      const who = c.player(player);
      // `use ;` would be a click on a block.
      if (k === 8 && item) c.order(player, 'use;');
      if (use && k === 8 + use) c.order(player, 'release-item');
      if (item === 'crossbow' && k === 11 + use) c.order(player, 'use;');
      if (k === 6 && !item && !dispensed) {
        c.shot = attempt(() => c.dimension.spawnEntity(`minecraft:${kind}`, c.at([0.5, 1, 3])));
        if (!c.shot) {
          c.run(`structure load tech:${kind} ${c.text([0, 1, off < OFF ? 1 : 3])}`, false);
          c.shot = c.dimension.getEntities({ location: c.at([0.5, 1, off < OFF ? 1.5 : 3.5]), maxDistance: 3, type: `minecraft:${kind}` })[0];
        }
        const thrown = attempt(() => c.shot.getComponent('minecraft:projectile'));
        if (thrown) {
          attempt(() => { thrown.owner = who; });
          const failed = attempt(() => (thrown.shoot({ x: 0, y: 0, z: speed }, { uncertainty: 0 }), 'shot'));
          c.told.push([k, 'way', failed ?? 'refused']);
        } else {
          c.told.push([k, 'way', attempt(() => (c.shot.applyImpulse({ x: 0, y: 0, z: speed }), 'pushed')) ?? 'refused']);
        }
      }
      if ((item || dispensed) && !c.shot) c.shot = born.find((e) => e.isValid && e.typeId === `minecraft:${kind}` && Math.abs(e.location.x - c.origin.x) < 40);
      if (c.shot && k >= 6) {
        if (c.shot.isValid) {
          const v = c.shot.getVelocity();
          c.path.push([k, ...vec(c.shot.location, c.origin), ...vec(v)]);
          if (c.met === undefined && c.path.length > 1 && v.z < 0 && c.shot.location.z - c.origin.z > off - 3) c.met = k;
          if (c.met !== undefined && k === c.met + leaves && c.one.isValid) {
            c.one.teleport(c.at([20, 0, 20]));
            c.told.push([k, 'the breeze leaves']);
          }
          const owner = attempt(() => c.shot.getComponent('minecraft:projectile')?.owner?.typeId.slice(10)) ?? 'nobody';
          if (owner !== c.owner) c.told.push([k, 'owner', (c.owner = owner)]);
        } else if (c.owner !== 'gone') c.told.push([k, 'gone', (c.owner = 'gone')]);
      }
      if (k === 30 || k === 55) c.told.push([k, 'player', vec(who.location, c.origin)]);
      for (let n = hurts.length - 1; n >= 0; n--)
        if (Math.abs(hurts[n][0].x - c.origin.x) < 60) c.told.push([k, 'hurt', hurts.splice(n, 1)[0].slice(1)]);
      if (c.one.isValid && k % 10 === 5) c.told.push([k, 'breeze', vec(c.one.location, c.origin)]);
      if (k === LENGTH - 1) {
        c.note(`${kind} ${item ? `from ${item}` : dispensed ? 'dispensed' : `at ${speed}`}${off < OFF ? ' near' : ''}, ${leaves}`, { path: c.path, told: c.told });
        for (let n = born.length - 1; n >= 0; n--) if (!born[n].isValid || Math.abs(born[n].location.x - c.origin.x) < 60) born.splice(n, 1);
      }
    },
  };
});
