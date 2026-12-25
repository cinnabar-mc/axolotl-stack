// M2: what each mob leaves when it dies, and the experience a player gets of it: killed by the player's blow, by a fall and
// by /kill. Eight players, each kills one after the other three blocks away, and is given the orbs.
import { PLACES, PLAYERS, options as eight, ready } from './clicks.js';
import { shared } from './shared.js';

export const options = { ...eight, time: 'midnight', rules: ['keepinventory true', 'naturalregeneration false'] };
// A player takes one orb after the other: a round that is about them waits until none is left.
const LENGTH = shared.orbs ? 62 : 34;
const own = PLAYERS.map((_, i) => shared.rounds.filter((_, n) => n % PLAYERS.length === i));
const near = (c, type) => c.dimension.getEntities({ location: c.at([0.5, 0, 0.5]), maxDistance: 8, ...(type ? { type } : { excludeTypes: ['minecraft:player'] }) });
export const scenarios = Object.fromEntries(PLAYERS.map((player, i) => [`spoils ${i}`, {
  origin: [PLACES[i][0], -60, PLACES[i][1]],
  ticks: own[i].length * LENGTH + 10,
  build: (c) => ready(c, player),
  each(c, t) {
    const round = own[i][Math.floor(t / LENGTH)];
    if (!round) return;
    const [kind, way, event] = round;
    const k = t % LENGTH;
    const who = c.player(player);
    if (k === 0) {
      near(c).forEach((e) => e.remove());
      who.resetLevel();
      who.runCommand('clear @s');
      const { x, y, z } = c.at([0.5, 0, 3.5]);
      c.run(`summon ${kind} ${x} ${y} ${z}${event ? ` 0 0 ${event}` : ''}`);
    }
    if (k === 1) {
      const all = near(c).filter((e) => e.typeId.startsWith(`minecraft:${kind}`));
      for (const one of all) {
        if (way === 'kill') one.kill();
        else for (let i = 0; i < 3 && one.isValid && one.getComponent('minecraft:health')?.currentValue > 0; i++) one.applyDamage(10000, way === 'player' ? { cause: 'entityAttack', damagingEntity: who } : { cause: way });
      }
      c.many = all.length;
    }
    // Loot comes with the blow, experience when the body goes.
    if (k === 26) {
      c.spoils = near(c, 'minecraft:item').map((e) => c.stackOf(e)).sort();
      c.orbs = near(c, 'minecraft:xp_orb');
      c.many = c.orbs.length;
      c.others = near(c).filter((e) => !['minecraft:item', 'minecraft:xp_orb'].includes(e.typeId)).map((e) => e.typeId.slice(10)).sort();
      near(c, 'minecraft:item').forEach((e) => e.remove());
      c.orbs.forEach((e) => e.teleport(who.location));
    }
    if (shared.orbs && k > 26 && k < LENGTH - 2) near(c, 'minecraft:xp_orb').forEach((e) => e.teleport(who.location));
    if (shared.orbs && k === LENGTH - 1) c.note(`${kind}${event ? ' young' : ''}`, [who.getTotalXp(), c.many, near(c, 'minecraft:xp_orb').length]);
    else if (k === LENGTH - 1) c.note(`${kind}${event ? ' young' : ''}, ${way}`, [c.spoils, who.getTotalXp(), c.many, ...(c.others.length ? [c.others] : [])]);
  },
}]));
