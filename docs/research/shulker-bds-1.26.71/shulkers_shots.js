// Eight survival players in bays of glass open to the east (levitation and the blows would carry them off), a shulker of its own for each: straight ahead at
// 4, 8, 15 and 17 blocks, and off to the side. When it shoots, where each bullet is every tick, what a hit costs and how long it lifts.
import { EYE, RULES, born, clean, hurts, attempt, shulker, tick, vec } from './shulkers.js';
const PLAYERS = [EYE, 'Placer1', 'Placer2', 'Placer3', 'Placer4', 'Placer5', 'Placer6', 'Placer7'];
const AWAY = [[4, 0], [8, 0], [15, 0], [17, 0], [8, 6], [5, -4], [12, 7], [16, 0]];
const SPOT = PLAYERS.map((_, i) => [(i % 4) * 44 - 66, i < 4 ? -30 : 30]);
export const options = { players: PLAYERS, stand: SPOT.map(([x, z]) => [x + 0.5, -60, z + 0.5, 0, 0]), settle: 40, time: 'midnight', areas: [], rules: RULES };
export const scenarios = Object.fromEntries(PLAYERS.map((player, i) => [`shots ${AWAY[i].join(' ')}`, {
  origin: [SPOT[i][0], -60, SPOT[i][1]], ticks: 1500,
  build(c) {
    clean(c, 25);
    c.fill([-1, 0, -1], [0, 2, 1], 'glass').fill([0, 0, 0], [0, 1, 0], 'air');
    c.run(`gamemode survival ${player}`, false);
    c.run(`effect ${player} health_boost infinite 200 true`, false);
    c.run(`effect ${player} instant_health 1 20 true`, false);
    c.run(`tp ${player} ${c.origin.x + 0.5} ${c.origin.y} ${c.origin.z + 0.5} 0 0`, false);
    c.shots = new Map();
  },
  each(c, t) {
    if (i === 0) tick(c, t);
    const who = c.player(player);
    if (t === 5) { c.one = shulker(c, [AWAY[i][0], 0, AWAY[i][1]]); c.note('is', c.one.id); }
    if (t < 5) return;
    for (let n = born.length - 1; n >= 0; n--) {
      const [e] = born[n];
      if (!e.isValid) { born.splice(n, 1); continue; }
      if (e.typeId !== 'minecraft:shulker_bullet') continue;
      const { x, z } = e.location;
      if (Math.abs(x - c.origin.x) < 22 && Math.abs(z - c.origin.z) < 29) { c.shots.set(e.id, { e, from: t, path: [], who: vec(who.location, c.origin) }); born.splice(n, 1); }
    }
    for (const [id, shot] of c.shots) {
      if (shot.e.isValid) shot.path.push([...vec(shot.e.location, c.origin), ...vec(shot.e.getVelocity())]);
      else { c.note('shot', { id, from: shot.from, to: t, who: shot.who, path: shot.path }); c.shots.delete(id); }
    }
    for (let n = hurts.length - 1; n >= 0; n--) if (hurts[n][0] === who.id) c.note('hurt', hurts.splice(n, 1)[0].slice(2));
    const lift = attempt(() => who.getEffect('levitation'));
    if (lift && lift.duration > (c.lift ?? 0)) c.note('lift', [lift.duration, lift.amplifier]);
    c.lift = lift?.duration ?? 0;
    c.change('player', vec(who.location, c.origin));
    c.change('shulker', c.one.isValid ? vec(c.one.location, c.origin) : null);
  },
}]));
