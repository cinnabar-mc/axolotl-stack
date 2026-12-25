// M14: how blazes, ghasts and snow golems shoot: when each shot leaves and from where, at a still survival player (a snow golem at a zombie).
import { world } from '@minecraft/server';

const P = 'BDSSweep';
export const options = { players: [P], stand: [[80.5, -60, 80.5]], settle: 60, time: 'midnight', areas: [], rules: ['mobgriefing false', 'dodaylightcycle false', 'dofiretick false', 'naturalregeneration false'] };
export const scenarios = {};
const shots = [];
const SHOTS = ['minecraft:small_fireball', 'minecraft:fireball', 'minecraft:snowball', 'minecraft:breeze_wind_charge_projectile'];
world.afterEvents.entitySpawn.subscribe(({ entity }) => entity.isValid && SHOTS.includes(entity.typeId) && shots.push([entity.typeId.slice(10), { ...entity.location }, { ...entity.getVelocity() }]));
const r = (n) => Math.round(n * 1e3) / 1e3;
let shift = 0;
for (const [kind, up, far, ticks] of [['blaze', 0, 8, 1200], ['blaze', 0, 20, 1200], ['blaze', 0, 40, 700], ['ghast', 12, 20, 900], ['ghast', 12, 50, 900], ['snow_golem', 0, 6, 300], ['breeze', 0, 8, 900]]) {
  scenarios[`${kind}, ${far} blocks`] = {
    origin: [80, -60, 80],
    shift,
    ticks,
    build(c) {
      c.dimension.getEntities({ excludeTypes: ['minecraft:player'] }).forEach((e) => e.remove());
      shots.length = 0;
      c.run(`gamemode ${kind === 'snow_golem' ? 'creative' : 'survival'} ${P}`, false);
      c.run(`effect ${P} clear`, false);
      c.run(`effect ${P} health_boost infinite 200 true`, false);
      c.run(`effect ${P} fire_resistance infinite 0 true`, false);
      c.run(`effect ${P} instant_health 1 20 true`, false);
      c.run(`tp ${P} ${c.at([0, 0, 0]).x + 0.5} ${c.origin.y} ${c.origin.z + 0.5}`, false);
    },
    at: {
      20(c) {
        c.one = c.dimension.spawnEntity(`minecraft:${kind}`, c.at([0.5, up, 0.5 + far]));
        c.one.addEffect('slowness', 20000, { amplifier: 255, showParticles: false });
        if (kind === 'snow_golem') c.dimension.spawnEntity('minecraft:zombie', c.at([4.5, 0, 0.5 + far])).addEffect('slowness', 20000, { amplifier: 255, showParticles: false });
      },
      [ticks - 1]: (c) => c.dimension.getEntities({ excludeTypes: ['minecraft:player'] }).forEach((e) => e.remove()),
    },
    each(c, t) {
      if (t < 21 || !c.one.isValid) return;
      const { x, y, z } = c.one.location;
      for (const [what, at, v] of shots.splice(0)) c.note('shot', [what, r(at.x - x), r(at.y - y), r(at.z - z), r(v.x), r(v.y), r(v.z)]);
      if (t % 20 === 0) c.note('at', [r(x - c.origin.x), r(y - c.origin.y), r(z - c.origin.z)]);
    },
  };
  shift += ticks + 10;
}
