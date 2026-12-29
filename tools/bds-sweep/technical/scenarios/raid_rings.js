// Backlog B5: where the waves of a raid come on BDS 1.26.71: four villages of three beds in one flat world, their bells in different
// places, one player in each. Every wave is noted raider by raider in the tick it comes and killed three ticks later; the last one is left alive,
// and what the world then holds of the raids is read after the stop (raid_rings.py).
import { bed, villager } from './village.js';

// The bell from the middle bed.
const BELLS = { Rada: [11, 0, 0], Radb: [30, 0, 0], Radc: [0, 0, 26], Radd: [4, 0, 3] };
const PLACES = { Rada: [0, 0], Radb: [320, 0], Radc: [0, 320], Radd: [320, 320] };
const NAMES = Object.keys(BELLS);
export const options = { players: NAMES, stand: NAMES.map((name) => [PLACES[name][0] + 14.5, -60, PLACES[name][1] + 8.5]), settle: 5, areas: [], time: 'noon', rules: ['naturalregeneration false', 'domobspawning false'] };
const RAIDERS = ['pillager', 'vindicator', 'evocation_illager', 'ravager', 'witch'].map((name) => `minecraft:${name}`);
export const scenarios = {};
for (const name of NAMES) {
  const [ox, oz] = PLACES[name];
  scenarios[`bell ${BELLS[name].join(' ')}`] = {
    origin: [ox + 8, -60, oz + 8],
    ticks: 1960,
    build(c) {
      c.set(BELLS[name], 'bell', { attachment: 'standing' });
      for (const z of [-6, 0, 6]) (bed(c, [0, 0, z]), villager(c, [4, 0, z]));
      c.run(`gamemode survival ${name}`);
      c.run(`effect ${name} resistance infinite 255 true`);
    },
    at: { 200: (c) => c.run(`effect ${name} raid_omen 2 0`) },
    each(c, t) {
      const who = c.player(name);
      if (!who) return;
      if (t % 20 === 0) who.teleport(c.at([6.5, 0, 0.5]));
      if (t === 700 && !c.waves) (c.note('event', 'bad omen'), c.run(`effect ${name} bad_omen 600 0`));
      c.change('effects', who.getEffects().map((e) => e.typeId.replace('minecraft:', '')).filter((e) => e !== 'resistance').sort());
      const raiders = c.dimension.getEntities({ location: c.at([0, 0, 0]), maxDistance: 140 }).filter((e) => RAIDERS.includes(e.typeId));
      c.seen ??= new Set();
      const fresh = raiders.filter((e) => !c.seen.has(e.id));
      if (fresh.length) {
        fresh.forEach((e) => c.seen.add(e.id));
        if (!c.came || t > c.came + 100) ((c.waves = (c.waves ?? 0) + 1), (c.came = t));
        c.note('wave', [c.waves, fresh.map((e) => [e.typeId.slice(10), ...[e.location.x - c.origin.x, e.location.y - c.origin.y, e.location.z - c.origin.z].map((n) => Math.round(n * 1e3) / 1e3)])]);
      }
      if (c.came && t < 1850 && t >= c.came + 3 && t % 5 === 0) raiders.forEach((e) => e.applyDamage(10000, { cause: 'entityAttack', damagingEntity: who }));
      if (t % 100 === 0) c.change('villagers', c.dimension.getEntities({ type: 'minecraft:villager_v2', location: c.at([0, 0, 0]), maxDistance: 100 }).length);
    },
  };
}
