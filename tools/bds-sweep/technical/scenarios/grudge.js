// B2: what a warden still holds against whom after the server stopped and started: angry at a cow, at a player, at both.
// The cows and the wardens stand still; `warden_probe.py` gives the wardens a heart that tells their anger.
import { system } from '@minecraft/server';
import { shared } from './shared.js';

export const options = { players: ['BDSSweep'], back: true, stop: 120, settle: 40, time: 'noon', stand: [[8.5, -60, 22.5, 180, 0]], rules: ['naturalregeneration false'] };
const still = (e) => e.addEffect('slowness', 20000, { amplifier: 255, showParticles: false });
const blow = (e, by) => e.applyDamage(1, { cause: 'entityAttack', damagingEntity: by });
const WHO = ['cow', 'player', 'both'];
export const scenarios = { grudge: {
  origin: [8, -60, 8], ticks: 300,
  each(c, t) {
    c.run(`tellraw @a {"rawtext":[{"text":"bds-sweep:mark T ${t} ;"}]}`, false);
    const player = c.player('BDSSweep');
    if (shared.session !== 2) {
      if (t === 0) c.order('BDSSweep', 'sneak on');
      if (t === 5) {
        c.dimension.getEntities({ families: ['mob'], excludeTypes: ['minecraft:player'] }).forEach((e) => e.remove());
        c.pairs = WHO.map((who, i) => {
          const at = (z) => c.at([-12 + 12 * i + 0.5, 0, z]);
          const cow = c.dimension.spawnEntity('minecraft:cow', at(-3.5));
          const warden = c.dimension.spawnEntity('minecraft:warden', at(0.5));
          [cow, warden].forEach(still);
          warden.addTag(who);
          cow.addTag(`cow of ${who}`);
          c.note('id', [who, warden.id, cow.id]);
          return [who, warden, cow];
        });
        c.note('player', player.id);
      }
      if (t === 20) for (const [who, warden, cow] of c.pairs) if (who !== 'player') blow(warden, cow);
      if (t === 40) for (const [who, warden] of c.pairs) if (who !== 'cow') blow(warden, player);
    } else if (t % 20 === 0) for (const e of c.dimension.getEntities({ type: 'minecraft:warden' })) c.change(`${e.getTags()[0]} is there`, [e.id, e.getComponent('minecraft:health').currentValue]);
  },
} };
