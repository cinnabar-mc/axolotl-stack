// B2: the sculk shrieker: how long it shrieks, when it warns again, which warden keeps it silent, where one comes out, whom it
// darkens. Eight players 96 blocks apart; `shared.rounds[i]` one after the other.
import { system, world } from '@minecraft/server';
import { shared } from './shared.js';

const PLAYERS = shared.players;
const SPACING = 96;
const spot = (i) => [8 + SPACING * (i % 4), 8 + SPACING * Math.floor(i / 4)];
export const options = {
  players: PLAYERS, settle: 40, time: 'noon', stand: PLAYERS.map((_, i) => [spot(i)[0] + 3.5, -60, spot(i)[1] + 0.5, 0, 0]),
  rules: ['naturalregeneration false', 'mobgriefing false', 'domobspawning true'],
};
const n = (v) => Math.round(v * 1e3) / 1e3;
const move = (c, p, x, y, z) => c.run(`tp ${p} ${c.origin.x + x + 0.5} ${c.origin.y + y} ${c.origin.z + z + 0.5}`);
// Where the shrieker stands above the ground.
const top = (round) => round.high ?? 0;
const lengths = PLAYERS.map((_, i) => shared.rounds[i].map((round) => round.ticks + 12));
const wardens = (c) => c.dimension.getEntities({ type: 'minecraft:warden', location: c.at([0, 0, 0]), maxDistance: 90 });
export const scenarios = Object.fromEntries(PLAYERS.map((player, i) => [`shrieker ${i}`, {
  origin: [spot(i)[0], -60, spot(i)[1]],
  ticks: lengths[i].reduce((a, b) => a + b, 0) + 5,
  each(c, t) {
    if (i === 0) c.run(`tellraw @a {"rawtext":[{"text":"bds-sweep:mark T ${t} ;"}]}`, false);
    // Only the shriekers bring mobs: what the world spawns goes.
    if (t % 20 === 0) c.dimension.getEntities({ families: ['mob'], excludeTypes: ['minecraft:player', 'minecraft:warden'], location: c.at([0, 0, 0]), maxDistance: 48 }).forEach((e) => e.remove());
    let k = t;
    let at = 0;
    while (at < lengths[i].length && k >= lengths[i][at]) k -= lengths[i][at++];
    const round = shared.rounds[i][at];
    if (!round) return;
    const who = c.player(player);
    if (k === 0) {
      wardens(c).forEach((e) => e.remove());
      c.fill([-7, 0, -7], [7, 14, 7], 'air');
      if (round.high) c.fill([0, 0, 0], [0, round.high - 1, 0], 'glass').fill([3, round.high - 1, 0], [3, round.high - 1, 0], 'glass');
      if (round.pit) c.fill([-7, 0, -7], [7, round.pit - 1, 7], 'stone').fill([-1, 0, -1], [1, 7, 1], 'air');
      if (round.shelf !== undefined) c.fill([-7, 0, -7], [7, round.shelf - 1, 7], 'glass').fill([-7, round.shelf, -7], [7, round.shelf + 3, 7], 'air').fill([-1, 0, -1], [1, 7, 1], 'air').fill([2, 0, 0], [3, 1, 0], 'air');
      c.run(`gamemode survival ${player}`, false);
      for (const line of ['clear', 'instant_health 1 20 true', 'resistance infinite 255 true']) c.run(`effect ${player} ${line}`, false);
      c.run(`setblock ${c.text([0, top(round), 0])} sculk_shrieker ["can_summon"=${round.placed ? 'false' : 'true'}]`, false);
      move(c, player, 3, top(round), 0);
    }
    if (k === 6 && round.warden !== undefined) {
      const [x, y, z] = round.warden;
      if (y > 0) c.fill([x - 1, y - 1, z - 1], [x + 1, y - 1, z + 1], 'glass');
      const one = c.dimension.spawnEntity('minecraft:warden', c.at([x + 0.5, y, z + 0.5]));
      one.addEffect('slowness', 20000, { amplifier: 255, showParticles: false });
    }
    if (k === 10) Object.assign(c, { told: [], seen: {}, known: new Set(wardens(c).map((e) => e.id)), began: t });
    const own = k - 10;
    if (own < 0 || own >= round.ticks) {
      if (k === round.ticks + 11) c.note(round.name, { began: c.began, ticks: round.ticks, told: c.told });
      return;
    }
    // It steps on the shrieker in every tick of a `step` window, and stands three blocks off otherwise.
    const steps = round.steps.some(([from, to]) => own >= from && own < to);
    const shrieks = c.describe([0, top(round), 0]);
    if (steps) move(c, player, own % 2 ? 0.2 : -0.2, top(round) + 0.5, 0);
    else if (round.away && own === round.steps[0][1]) move(c, player, 0, 0, round.away);
    else if (!round.away && round.steps.some(([, to]) => own === to)) move(c, player, 3, top(round), 0);
    // Beside the shrieker of the player before it while that one calls.
    else if (round.visit && own === 0) move(c, player, -SPACING, 0, round.visit);
    else if (round.visit && own === 40) move(c, player, 3, 0, 0);
    if (c.seen.shrieks !== shrieks) c.told.push([own, 'shrieks', shrieks.includes('active=true') || shrieks.includes('active=1')]);
    c.seen.shrieks = shrieks;
    for (const one of wardens(c)) {
      if (c.known.has(one.id)) continue;
      c.known.add(one.id);
      const { x, y, z } = one.location;
      c.told.push([own, 'a warden', [n(x - c.origin.x), n(y - c.origin.y), n(z - c.origin.z), n(one.getRotation().y)]]);
      if (!round.stays) system.runTimeout(() => one.isValid && one.remove(), 5);
    }
    const dark = who.getEffect('darkness');
    if (dark && (c.seen.dark ?? 0) < dark.duration) c.told.push([own, 'darkness', dark.duration]);
    c.seen.dark = dark?.duration ?? 0;
  },
}]));
