// B2: the warden, tick by tick: what it smells, hears and is touched by, its roar, blows and booms, how it comes and goes.
// Eight players 96 blocks apart, a warden each at a time. A mark in every tick gives the clients' packets their tick.
import { ItemStack, system, world } from '@minecraft/server';
import { shared } from './shared.js';

const PLAYERS = shared.players;
const SPACING = 96;
const spot = (i) => [8 + SPACING * (i % 4), 8 + SPACING * Math.floor(i / 4)];
export const options = {
  players: PLAYERS, settle: 40, time: 'noon', stand: PLAYERS.map((_, i) => [spot(i)[0] + 0.5, -60, spot(i)[1] + 0.5, 0, 0]),
  rules: ['naturalregeneration false', 'mobgriefing false', 'dofiretick false', 'domobloot false'],
};
const n = (v) => Math.round(v * 1e3) / 1e3;
const hurts = {};
let listening = false;
const listen = () => {
  if (listening) return;
  listening = true;
  world.afterEvents.entityHurt.subscribe(({ hurtEntity, damage, damageSource }) => {
    const name = hurtEntity.typeId === 'minecraft:player' ? hurtEntity.name : hurtEntity.id;
    (hurts[name] ??= []).push([n(damage), damageSource.cause, damageSource.damagingEntity?.typeId?.slice(10) ?? '']);
  });
};
const still = (e) => e.addEffect('slowness', 20000, { amplifier: 255, showParticles: false });
// A ball that falls straight down beside the warden, thrown by the player or by nobody.
const ball = (c, x, z, owner) => {
  const one = c.dimension.spawnEntity('minecraft:snowball', c.at([x + 0.5, 1.5, z + 0.5]));
  const flight = one.getComponent('minecraft:projectile');
  if (owner) flight.owner = owner;
  flight.shoot({ x: 0, y: -0.6, z: 0 });
};
const blow = (e, by, cause = 'entityAttack') => e.applyDamage(1, { cause, damagingEntity: by });
const shaft = (c) => c.fill([-1, 0, -1], [1, 3, 1], 'glass').fill([0, 0, 0], [0, 3, 0], 'air');
const move = (c, p, x, y, z) => c.run(`tp ${p} ${c.origin.x + x + 0.5} ${c.origin.y + y} ${c.origin.z + z + 0.5}`);
// The warden stands at [0, 0, 0], the player `away` blocks south of it and looks at it.
// `does` by tick from the warden's first; `built` before it comes.
const ACTS = {
  walk: { every: (c, p, t) => t % 20 === 0 && c.order(p, `move ${t % 40 ? -1 : 1} 0`), end: (c, p) => c.order(p, 'move 0 0') },
  sneakwalk: { start: (c, p) => c.order(p, 'sneak on'), every: (c, p, t) => t % 20 === 0 && c.order(p, `move ${t % 40 ? -1 : 1} 0`), end: (c, p) => (c.order(p, 'move 0 0'), c.order(p, 'sneak off')) },
  sneak: { start: (c, p) => c.order(p, 'sneak on'), end: (c, p) => c.order(p, 'sneak off') },
  still: {},
  // Struck once by the player at tick 10; it cannot walk.
  struck: { spawned: still, at: { 10: (c, p, e) => blow(e, c.player(p)) } },
  // The same, but it can walk.
  hunt: { at: { 10: (c, p, e) => blow(e, c.player(p)) } },
  // The player goes far away while it hunts.
  flee: { spawned: still, at: { 10: (c, p, e) => blow(e, c.player(p)), 40: (c, p) => move(c, p, 0, 0, 60), 400: (c, p) => move(c, p, 0, 0, 12) } },
  // Beside it for a few blows, then ten blocks off.
  pulled: { spawned: still, at: { 10: (c, p, e) => blow(e, c.player(p)), 60: (c, p) => move(c, p, 0, 0, 10) } },
  pulledlate: { spawned: still, at: { 10: (c, p, e) => blow(e, c.player(p)), 260: (c, p) => move(c, p, 0, 0, 10) } },
  shot: { spawned: still, at: { 10: (c, p, e) => blow(e, c.player(p), 'projectile') } },
  touch: { spawned: (e, c) => { still(e); shaft(c); }, start: (c, p) => c.order(p, 'sneak on'), at: { 20: (c, p) => move(c, p, 0, 0, 0), 120: (c, p) => move(c, p, 0, 0, 8) }, end: (c, p) => c.order(p, 'sneak off') },
  // Creative players do not count, so what is there is the cow's.
  cow: { mode: 'creative', spawned: (e, c) => { still(e); shaft(c); }, at: { 20: (c) => still(c.dimension.spawnEntity('minecraft:cow', c.at([0.5, 0, 0.5]))) } },
  cownear: { mode: 'creative', at: { 1: (c) => still(c.dimension.spawnEntity('minecraft:cow', c.at([0.5, 0, 4.5]))) } },
  both: { spawned: still, at: { 5: (c) => still(c.other = c.dimension.spawnEntity('minecraft:cow', c.at([4.5, 0, 0.5]))), 10: (c, p, e) => blow(e, c.other), 60: (c, p, e) => blow(e, c.player(p)) } },
  bothlate: { spawned: still, at: { 5: (c) => still(c.other = c.dimension.spawnEntity('minecraft:cow', c.at([4.5, 0, 0.5]))), 10: (c, p, e) => blow(e, c.player(p)), 60: (c, p, e) => (blow(e, c.other), blow(e, c.other), blow(e, c.other)) } },
  rise: { mode: 'creative', event: 'minecraft:spawn_emerging' },
  risenoisy: { event: 'minecraft:spawn_emerging', every: (c, p, t) => t % 20 === 0 && c.order(p, `move ${t % 40 ? -1 : 1} 0`), at: { 60: (c, p, e) => (e.applyDamage(5), blow(e, c.player(p))) }, end: (c, p) => c.order(p, 'move 0 0') },
  creative: { mode: 'creative' }, spectator: { mode: 'spectator' }, adventure: { mode: 'adventure' },
  // Nothing but the noise of one ball: it goes there when it may walk again.
  place: { mode: 'creative', spawned: still },
  // An arrow of the player's from right before it.
  arrow: { spawned: still, start: (c, p) => c.order(p, 'sneak on'), at: { 20: (c, p) => {
    const one = c.dimension.spawnEntity('minecraft:arrow', c.at([0.5, 1.5, 2.5]));
    one.getComponent('minecraft:projectile').owner = c.player(p);
    one.getComponent('minecraft:projectile').shoot({ x: 0, y: 0, z: -1.5 });
  } }, end: (c, p) => c.order(p, 'sneak off') },
  // It stands; the player is put into it, or walks against it.
  into: { spawned: still, start: (c, p) => c.order(p, 'sneak on'), every: (c, p, t) => t >= 20 && t < 120 && move(c, p, 0, 0, 0.4), end: (c, p) => c.order(p, 'sneak off') },
  against: { spawned: still, start: (c, p) => c.order(p, 'sneak on'), at: { 20: (c, p) => c.order(p, 'move 1 0') }, end: (c, p) => (c.order(p, 'move 0 0'), c.order(p, 'sneak off')) },
  // In a pen with it for some blows, then ten blocks off outside.
  torn: { spawned: (e, c) => c.fill([-1, 0, -1], [1, 3, 3], 'glass').fill([0, 0, 0], [0, 3, 2], 'air'), at: { 10: (c, p, e) => blow(e, c.player(p)), 225: (c, p) => move(c, p, 0, 0, 10) } },
  tornlater: { spawned: (e, c) => c.fill([-1, 0, -1], [1, 3, 3], 'glass').fill([0, 0, 0], [0, 3, 2], 'air'), at: { 10: (c, p, e) => blow(e, c.player(p)), 234: (c, p) => move(c, p, 0, 0, 10) } },
  // Hunting a cow it cannot reach.
  boomcow: { mode: 'creative', spawned: still, at: { 5: (c) => still(c.other = c.dimension.spawnEntity('minecraft:cow', c.at([0.5, 0, 8.5]))), 10: (c, p, e) => blow(e, c.other) } },
  // Out of reach in the middle of the charge.
  dodge: { spawned: still, at: { 10: (c, p, e) => blow(e, c.player(p)), 230: (c, p) => move(c, p, 0, 0, 20), 250: (c, p) => move(c, p, 0, 0, 8) } },
  // A noise the other way while it sniffs at the player; it may walk after that.
  lure: { spawned: still, start: (c, p) => c.order(p, 'sneak on'), at: { 60: (c, p, e) => e.removeEffect('slowness') }, end: (c, p) => c.order(p, 'sneak off') },
  // The cow is the nearer one.
  choice: { spawned: still, start: (c, p) => c.order(p, 'sneak on'), at: { 1: (c) => still(c.other = c.dimension.spawnEntity('minecraft:cow', c.at([-2.5, 0, 0.5]))), 84: (c, p, e) => e.removeEffect('slowness') }, end: (c, p) => c.order(p, 'sneak off') },
  ball: { spawned: still, start: (c, p) => c.order(p, 'sneak on'), end: (c, p) => c.order(p, 'sneak off') },
};
const lengths = PLAYERS.map((_, i) => shared.rounds[i].map((round) => round.ticks + 12));
export const scenarios = Object.fromEntries(PLAYERS.map((player, i) => [`warden ${i}`, {
  origin: [spot(i)[0], -60, spot(i)[1]],
  ticks: lengths[i].reduce((a, b) => a + b, 0) + 5,
  build: () => listen(),
  each(c, t) {
    if (i === 0) {
      c.run(`tellraw @a {"rawtext":[{"text":"bds-sweep:mark T ${t} ;"}]}`, false);
      // The animals of a new world.
      if (t < 200 && t % 20 === 0) c.dimension.getEntities({ families: ['mob'], excludeTypes: ['minecraft:player', 'minecraft:warden', 'minecraft:cow'] }).forEach((e) => e.remove());
    }
    let k = t;
    let at = 0;
    while (at < lengths[i].length && k >= lengths[i][at]) k -= lengths[i][at++];
    const round = shared.rounds[i][at];
    if (!round) return;
    const way = ACTS[round.way];
    const who = c.player(player);
    if (k === 0) {
      c.dimension.getEntities({ location: c.at([0, 0, 0]), maxDistance: 70, excludeTypes: ['minecraft:player'] }).forEach((e) => e.remove());
      c.fill([-8, 0, -8], [8, 6, 28], 'air').fill([-3, 7, -3], [3, 27, 3], 'air');
      c.run(`gamemode ${way.mode ?? 'survival'} ${player}`, false);
      for (const line of ['clear', 'instant_health 1 20 true', 'health_boost infinite 100 true']) c.run(`effect ${player} ${line}`, false);
      c.run(`clear ${player}`, false);
      c.order(player, 'sneak off');
      move(c, player, round.aside ?? 0, round.up ?? 0, round.away);
      c.run(`spawnpoint ${player} ${c.text([0, 0, round.away])}`, false);
      c.order(player, 'look 180 0');
      if (round.up) c.fill([-1, round.up - 1, round.away - 1], [1, round.up - 1, round.away + 1], 'glass');
      if (round.wall) c.fill([-8, 0, 2], [8, 6, 1 + (round.thick ?? 1)], round.wall);
      if (round.tower) c.fill([-2, 0, -2], [2, round.tower - 1, 2], 'stone');
      if (round.wear) ['head', 'chest', 'legs', 'feet'].forEach((slot, s) => c.run(`replaceitem entity ${player} slot.armor.${slot} 0 netherite_${['helmet', 'chestplate', 'leggings', 'boots'][s]}`));
      if (round.shield) (c.run(`replaceitem entity ${player} slot.weapon.offhand 0 shield`), c.order(player, 'sneak on'));
      way.start?.(c, player);
    }
    if (k === 6) c.run(`effect ${player} instant_health 1 20 true`, false);
    if (k === 10) {
      c.one = c.dimension.spawnEntity('minecraft:warden', c.at([0.5, round.tower ?? 0, 0.5]), way.event ? { spawnEvent: way.event } : undefined);
      way.spawned?.(c.one, c);
      Object.assign(c, { path: [], told: [], seen: {}, began: t });
      hurts[player] = [];
      hurts[c.one.id] = [];
      c.other = undefined;
    }
    const own = k - 10;
    if (own >= 0 && own < round.ticks) {
      const tell = (what, value) => {
        const text = JSON.stringify(value);
        if (c.seen[what] !== text) c.told.push([own, what, value]);
        c.seen[what] = text;
      };
      if (c.one.isValid) {
        way.every?.(c, player, own);
        way.at?.[own]?.(c, player, c.one);
        for (const [when, x, z, by] of round.balls ?? []) if (when === own) ball(c, x, z, by === 'nobody' ? undefined : who);
        if (round.free === own) c.one.removeEffect('slowness');
        const { x, y, z } = c.one.location;
        const place = [n(x - c.origin.x - 0.5), n(y - c.origin.y), n(z - c.origin.z - 0.5)];
        if (own % 5 === 0 && JSON.stringify(place) !== c.last) c.path.push([own, ...place]);
        c.last = JSON.stringify(place);
        tell('target', c.one.target?.typeId?.slice(10) ?? 'none');
      } else tell('gone', true);
      for (const hurt of hurts[player].splice(0)) c.told.push([own, 'hurts the player', [...hurt, n(Math.hypot(who.location.x - c.at([0, 0, 0]).x - 0.5, who.location.z - c.at([0, 0, 0]).z - 0.5))]]);
      for (const hurt of (hurts[c.one.id] ?? []).splice(0)) c.told.push([own, 'is hurt', hurt]);
      if (c.other) for (const hurt of (hurts[c.other.id] ??= []).splice(0)) c.told.push([own, 'hurts the cow', hurt]);
      const dark = who.getEffect('darkness');
      if (dark && (c.seen.dark ?? 0) < dark.duration) c.told.push([own, 'darkness', dark.duration, dark.amplifier]);
      c.seen.dark = dark?.duration ?? 0;
    }
    if (k === round.ticks + 11) {
      way.end?.(c, player);
      c.order(player, 'sneak off');
      c.note(round.name, { began: c.began, ticks: round.ticks, id: c.one.id, path: c.path, told: c.told });
      if (c.one.isValid) c.one.remove();
    }
  },
}]));
