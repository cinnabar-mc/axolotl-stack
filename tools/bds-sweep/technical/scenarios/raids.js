// For the raid lane: a village of three beds, three villagers and a bell, and a player in it who gets Bad Omen: what of a
// raid comes when, who rings the bell, where the villagers go. Every wave is killed 200 ticks after it came, half of it at
// 160. `SPAWNING=off` turns doMobSpawning off. MODE join: others are summoned during the first wave and left alive; away:
// the player is 600 blocks off for a minute during the second wave; restart: the server stops during the second wave;
// bell: no raid, only the bell and a pillager; guests: two of the first wave stay alive, and a vindicator, a ravager and a witch
// are summoned one after the other: the bar (the health left of the health there was) tells when each is counted in; near: the three stand
// 20 blocks south of the bell from the start, and one raider of the wave is put nearer to the bell from FROM step by step.
// watchers: four more players: one stands by, one hits a raider of each wave and kills none, one kills a single raider from 100 blocks away,
// and one is put farther and farther off during the second wave, to see from where the bar is shown; who is a hero in the end.
import { bed, villager } from './village.js';
import { shared } from './shared.js';

const P = 'BDSSweep';
const { mode } = shared;
const WATCHERS = mode === 'watchers' ? { Beside: [4.5, -60, 16.5], Hitter: [20.5, -60, 12.5], FarOne: [108.5, -60, 8.5], Walker: [16.5, -60, 20.5] } : {};
export const options = { players: [P, ...Object.keys(WATCHERS)], stand: [[12.5, -60, 8.5], ...Object.values(WATCHERS)], settle: 5, first: [8, 8], areas: [], stop: shared.stop, back: true, time: 'noon', rules: ['naturalregeneration false', `domobspawning ${shared.spawning}`] };
const RAIDERS = ['pillager', 'vindicator', 'evocation_illager', 'ravager', 'witch', 'vex'].map((name) => `minecraft:${name}`);
const LENGTH = { bell: 3000, guests: 4300, near: 3000, watchers: 7500 }[mode] ?? 6500;
const round = (n) => Math.round(n * 10) / 10;
const where = (c, e) => [e.location.x - c.origin.x, e.location.y - c.origin.y, e.location.z - c.origin.z].map(round);
const all = (c, types) => c.dimension.getEntities().filter((e) => types.includes(e.typeId));
const tell = (c, t) => {
  const who = c.player(P);
  if (!who) return;
  // Slimes of the flat world knock a player that nothing hurts farther and farther off.
  for (const slime of c.dimension.getEntities({ type: 'minecraft:slime' })) slime.remove();
  if (!c.gone && t > 5 && Math.hypot(who.location.x - 12.5, who.location.z - 8.5) > 3) c.run(`tp ${P} 12.5 -60 8.5`, false);
  c.change('effects', who.getEffects().map((e) => `${e.typeId.replace('minecraft:', '')} ${e.amplifier}`).filter((e) => !/health_boost|resistance/.test(e)).sort());
  c.seen ??= new Map();
  const raiders = all(c, RAIDERS);
  for (const one of raiders) {
    if (c.seen.has(one.id)) continue;
    c.seen.set(one.id, one.typeId.slice(10));
    c.note('raider', [one.typeId.slice(10), ...where(c, one)]);
    c.came = t;
  }
  c.change('raiders', raiders.length);
  c.change('others', all(c, ['minecraft:fireworks_rocket', 'minecraft:iron_golem', 'minecraft:zombie']).map((e) => e.typeId.slice(10)).sort());
  let bell;
  try {
    bell = c.describe([0, 0, 0]);
  } catch (error) {
    bell = 'unloaded';
  }
  c.change('bell', bell);
  if (t % 20 === 0) {
    c.change('villagers', all(c, ['minecraft:villager_v2']).map((e) => where(c, e)).sort((a, b) => a[2] - b[2]));
    if (t % 100 === 0) c.change('raiders at', raiders.map((e) => [e.typeId.slice(10), ...where(c, e)]));
  }
  return raiders;
};
const killed = (c, victims, by = P) => victims.forEach((e) => e.isValid && e.applyDamage(10000, { cause: 'entityAttack', damagingEntity: c.player(by) }));
// Where the walker goes, 40 ticks each: [east, up, south] of the bell.
const line = (...far) => far;
const WALK = [
  ...line(40, 52, 56, 58, 60, 61, 62, 63, 64, 65, 66, 67, 68, 70, 72, 76, 80, 96).map((n) => [n, 0, 0]),
  ...line(40, 52, 56, 58, 60, 62, 64, 66, 68, 70, 72, 74, 76, 78, 80, 96).map((n) => [-n, 0, 0]),
  ...line(20, 36, 40, 42, 43, 44, 45, 46, 48, 52, 56, 60, 64, 68, 80).map((n) => [0, n, 0]),
  ...line(40, 44, 48, 52, 56, 60, 64, 68).map((n) => [n, 0, n]),
];
const watch = (c, t) => {
  for (const [name, [x, y, z]] of Object.entries(WATCHERS)) {
    const who = c.player(name);
    if (!who) continue;
    c.change(`effects of ${name}`, who.getEffects().map((e) => `${e.typeId.replace('minecraft:', '')} ${e.amplifier}`).filter((e) => !/health_boost|resistance/.test(e)).sort());
    const at = name === 'Walker' && c.walk ? c.walk : [x - 8, y + 60, z - 8];
    // The walker hangs in the air; the others are put back when something pushed them.
    if (name === 'Walker' ? c.walk : t % 20 === 0) who.teleport(c.at([at[0] + 0.5, at[1], at[2] + 0.5]));
  }
};
export const scenarios = {
  [mode]: {
    ticks: LENGTH,
    unloaded: true,
    build(c) {
      c.set([0, 0, 0], 'bell', { attachment: 'standing' });
      for (const z of [-6, 0, 6]) {
        // A hut around each bed, with an open side.
        c.fill([-12, 0, z - 2], [-7, 3, z + 2], 'planks').fill([-11, 0, z - 1], [-7, 2, z + 1], 'air');
        bed(c, [-11, 0, z]);
        villager(c, [-6, 0, z]);
      }
      c.run(`gamemode survival ${P}`);
      c.run(`effect ${P} resistance infinite 255 true`);
      for (const name of Object.keys(WATCHERS)) (c.run(`gamemode survival ${name}`), c.run(`effect ${name} resistance infinite 255 true`), c.run(`effect ${name} slow_falling infinite 0 true`));
    },
    at: {
      ...(mode === 'bell' ? {
        400: (c) => c.order(P, `use-on ${c.text([0, 0, 0])} 1`),
        1400: (c) => {
          c.guest = c.dimension.spawnEntity('minecraft:pillager', c.at([24.5, 0, 0.5]));
          c.guest.addEffect('slowness', 20000, { amplifier: 255, showParticles: false });
          c.note('event', 'a pillager 24 away');
        },
        1800: (c) => c.order(P, `use-on ${c.text([0, 0, 0])} 1`),
        2300: (c) => (c.guest.remove(), c.note('event', 'the pillager is gone')),
      } : { 300: (c) => (c.run(`effect ${P} bad_omen 6000 0`), c.note('event', 'bad omen')) }),
    },
    over: (c) => c.over,
    each(c, t) {
      const raiders = tell(c, t);
      if (mode === 'watchers') watch(c, t);
      if (mode === 'near' && raiders && c.came !== undefined) {
        c.first ??= t;
        const since = t - c.first;
        if (since === 40) killed(c, raiders.slice(0, 2));
        if (since === 60) [c.member, c.other] = raiders;
        if (since === 80) for (const [n, kind] of ['vindicator', 'ravager', 'witch'].entries()) c.dimension.spawnEntity(`minecraft:${kind}`, c.at([2 * n - 1.5, 0, 20.5]));
        // The wave's other one stays far off in the south-east.
        if (since === 100) c.other.teleport(c.at([60.5, 0, 60.5]));
        if (since % 20 === 0 && since > 59) for (const one of raiders) for (const effect of ['resistance', 'slowness']) one.addEffect(effect, 200, { amplifier: 255, showParticles: false });
        // So many blocks from the bell, for 60 ticks each.
        const steps = [60, 52, 46, 42, 40, 38, 36, 34, 32, 30, 28, 27, 26, 25, 24, 23, 22, 21, 20, 18, 16, 14, 12];
        const step = (since - 200) / 60;
        if (Number.isInteger(step) && steps[step] !== undefined && c.member?.isValid) {
          const far = steps[step];
          c.member.teleport(c.at({ east: [0.5 + far, 0, 0.5], north: [0.5, 0, 0.5 - far], west: [0.5 - far, 0, 0.5] }[shared.from]));
          c.note('event', `a raider of the wave ${far} ${shared.from} of the bell`);
        }
        return;
      }
      if (mode === 'guests' && raiders && c.came !== undefined) {
        c.first ??= t;
        const since = t - c.first;
        if (since === 40) killed(c, raiders.slice(0, 2));
        const kind = { 100: 'vindicator', 500: 'ravager', 900: 'witch' }[since];
        if (kind) {
          const guest = c.dimension.spawnEntity(`minecraft:${kind}`, c.at([14.5, 0, 6.5]));
          if (shared.still) guest.addEffect('slowness', 20000, { amplifier: 255, showParticles: false });
          c.note('event', `guest: ${kind}`);
        }
        // Nobody hurts them, nor they the villagers: only who is counted in moves the bar.
        for (const one of raiders) if (since > 41 && since % 20 === 0) one.addEffect('resistance', 200, { amplifier: 255, showParticles: false });
        return;
      }
      if (!raiders || mode === 'bell' || c.came === undefined) return;
      const since = t - c.came;
      // Over for good: no wave for a minute and a quarter.
      if (raiders.length) c.alive = t;
      if (mode !== 'away' && since > 1500 && t - c.alive > 1500) c.over = true;
      if (since === 0) {
        c.wave = (c.wave ?? 0) + 1;
        c.note('wave', c.wave);
        c.fight = mode === 'away' && c.wave === 2 ? 1500 : mode === 'watchers' && c.wave === 2 ? (shared.short ? 160 : WALK.length * 40 + 120) : 160;
      }
      if (mode === 'join' && c.wave === 1 && since === 20) {
        c.guests = ['vindicator', 'pillager', 'ravager', 'witch', 'zombie'].map((name, i) => c.dimension.spawnEntity(`minecraft:${name}`, c.at([14.5, 0, i * 3 - 6])));
        c.guests.push(c.dimension.spawnEntity('minecraft:vindicator', c.at([70.5, 0, 0.5])));
        c.guests.forEach((e) => (c.seen.set(e.id, 'guest'), e.addEffect('slowness', 20000, { amplifier: 255, showParticles: false })));
        c.note('event', 'guests: vindicator, pillager, ravager, witch, zombie; a vindicator 70 away');
      }
      if (mode === 'away' && c.wave === 2 && since === 60) ((c.gone = true), c.run(`tp ${P} ${c.text([600, 0, 0])}`), c.note('event', 'away'));
      if (mode === 'away' && c.wave === 2 && since === 1260) ((c.gone = false), c.run(`tp ${P} ${c.text([4, 0, 0])}`), c.note('event', 'back'));
      const guests = new Set((c.guests ?? []).map((e) => e.id));
      const own = raiders.filter((e) => !guests.has(e.id));
      if (mode === 'watchers') {
        const step = (since - 40) / 40;
        if (c.wave === 2 && !shared.short && Number.isInteger(step) && step >= 0 && step <= WALK.length) {
          c.walk = WALK[step];
          c.mark(c.walk ? `walker at ${c.walk.join(' ')}` : 'walker back');
        }
        if (since === 100 && own[0]?.isValid) own[0].applyDamage(1, { cause: 'entityAttack', damagingEntity: c.player('Hitter') });
        if (since === c.fight - 10 && c.wave === 1) (killed(c, own.slice(-1), 'FarOne'), c.note('event', 'FarOne kills one'));
      }
      if (since === c.fight) killed(c, own.slice(0, Math.ceil(own.length / 2)));
      if (since >= c.fight + 40 && since % 20 === 0 && own.length) killed(c, own);
      if (mode === 'join' && since === 900) (c.note('event', 'the guests die'), killed(c, c.guests));
      if (mode === 'join' && since === 940) c.guests.forEach((e) => e.isValid && e.remove());
    },
  },
};
