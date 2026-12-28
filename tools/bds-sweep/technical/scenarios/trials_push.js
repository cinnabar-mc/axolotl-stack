// B3: how hard a burst of wind pushes whom: players and actors at set places beside one, every tick after it; and what falls it spares.
import { world } from '@minecraft/server';
import { PLAYERS, SPOTS, attempt, hold, launch, make, options as four, place, r, stand, sweep, vec } from './trials.js';

export const options = four;
const hurts = [];
world.afterEvents.entityHurt.subscribe(({ hurtEntity, damage, damageSource: { cause } }) => hurts.push([hurtEntity.id, r(damage), cause]));
const WIND = 'wind_charge_projectile';
const BREEZE = 'breeze_wind_charge_projectile';
const rounds = [];
// Pushes: [who, burst [x, height, z] from its feet, kind, mode].
for (const kind of [WIND, BREEZE]) {
  for (const x of [0, 0.3, 0.7, 1, 1.5, 2, 2.35, 3, 4, 5]) for (const who of ['player', 'pig', 'zombie']) rounds.push({ who, off: [x, 0, 0], kind });
  for (const off of [[1, 1, 0], [1, 2, 0], [0.8, 0, 0.8], [2, 1, 1]]) for (const who of ['player', 'pig']) rounds.push({ who, off, kind });
  for (const mode of ['creative', 'flying', 'adventure', 'spectator', 'sneaking', 'netherite']) rounds.push({ who: 'player', off: [1, 0, 0], kind, mode });
  for (const who of ['iron_golem', 'armor_stand', 'chicken', 'item', 'tnt', 'xp_orb', 'arrow', 'boat', 'minecart', 'breeze', 'creaking', 'villager_v2', 'shulker', 'snowball', 'ender_crystal', 'warden', 'falling_block'])
    rounds.push({ who, off: [1, 0, 0], kind });
}
const PUSH = 34;
// Falls: how it leaves a ledge `high` blocks over the floor.
for (const kind of [WIND, BREEZE]) for (const high of [0, 2, 4, 6, 10, 16]) rounds.push({ fall: 'burst', high, kind });
for (const high of [4, 10, 16]) rounds.push({ fall: 'walk', high });
for (const high of [6, 10]) rounds.push({ fall: 'burst, stood, then walk', high, kind: WIND });
for (const high of [12, 20]) rounds.push({ fall: 'burst on the way down', high, kind: WIND });
const FALL = 130;
const shoot = (c, kind, x, y, z, v, owner) => launch(c, kind, [x - c.origin.x, y - c.origin.y, z - c.origin.z], [v.x, v.y, v.z], owner);
const own = PLAYERS.map((_, i) => rounds.filter((_, n) => n % PLAYERS.length === i));
const starts = own.map((mine) => {
  let at = 0;
  return mine.map((round) => (at += round.fall ? FALL : PUSH) - (round.fall ? FALL : PUSH));
});
const total = own.map((mine) => mine.reduce((sum, round) => sum + (round.fall ? FALL : PUSH), 0));
export const scenarios = {};
const falls = (c, k, { fall, high, kind }, player) => {
  const who = c.player(player);
  const x = c.origin.x + 0.5;
  const z = c.origin.z + 0.5;
  const y = c.origin.y + high;
  if (k === 0) {
    c.fill([-4, 0, -4], [4, 30, 12], 'air');
    if (high && fall !== 'burst on the way down') c.fill([-1, high - 1, -1], [1, high - 1, 1], 'stone');
    stand(c, player, [0.5, high, 0.5]);
    c.order(player, 'move 0 0');
    c.order(player, 'look 0 0');
    c.done = false;
  }
  if (k < 10) hurts.length && hurts.splice(0, hurts.length, ...hurts.filter(([id]) => id !== who.id));
  if (fall === 'burst' && k === 12) shoot(c, kind, x, y + 0.5, z, { x: 0, y: -0.5, z: 0 }, kind === WIND ? who : undefined);
  if (fall === 'burst' && k === 15) c.order(player, 'move 1 0');
  if (fall === 'walk' && k === 12) c.order(player, 'move 1 0');
  if (fall.includes('stood') && k === 12) shoot(c, kind, x, y + 0.5, z, { x: 0, y: -0.5, z: 0 }, who);
  if (fall.includes('stood') && k === 70) c.order(player, 'move 1 0');
  if (fall === 'burst on the way down') {
    if (k === 1) c.set([1, 8, 0], 'stone');
    if (!c.done && who.location.y - c.origin.y < 9.5) {
      c.done = true;
      shoot(c, kind, x + 0.2, c.origin.y + 8.5, z, { x: 0.5, y: 0, z: 0 }, who);
      c.path.push([k, 'shot']);
    }
  }
  // Walks no farther than it needs to get off.
  if (who.location.z - c.origin.z > 4) c.order(player, 'move 0 0');
  if (k >= 10) c.path.push([k, ...vec(who.location, c.origin), r(who.fallDistance ?? -1), who.isOnGround ? 1 : 0]);
  for (let n = hurts.length - 1; n >= 0; n--) if (hurts[n][0] === who.id) c.told.push([k, ...hurts.splice(n, 1)[0].slice(1)]);
  if (k === FALL - 1) {
    c.order(player, 'move 0 0');
    c.note(`fall: ${fall}, ${high} high${kind ? `, ${kind}` : ''}`, { path: c.path.filter(([, , , , , ground], n) => n % 2 === 0 || ground), told: c.told });
  }
};
const pushes = (c, k, { who: name, off, kind, mode }, player) => {
  const user = c.player(player);
  if (k === 0) {
    sweep(c);
    c.fill([-7, 0, -4], [7, 6, 4], 'air');
    c.order(player, `sneak ${mode === 'sneaking' ? 'on' : 'off'}`);
    stand(c, player, name === 'player' ? [0.5, 0, 0.5] : [0.5, 0, -12.5], { flying: 'creative' }[mode] ?? (['creative', 'spectator', 'adventure'].includes(mode) ? mode : 'survival'));
    c.run(`replaceitem entity ${player} slot.armor.chest 0 ${mode === 'netherite' ? 'netherite_chestplate' : 'air'}`, false);
    if (off[1]) c.fill([Math.floor(0.5 + off[0]), 0, Math.floor(0.5 + off[2])], [Math.floor(0.5 + off[0]), off[1] - 1, Math.floor(0.5 + off[2])], 'stone');
    if (name === 'player') c.one = user;
    else {
      if (name === 'item') c.one = c.drop([0, 0, 0], 'cobblestone');
      else c.one = make(c, name, [0.5, 0, 0.5]);
      if (c.one) hold(c.one);
      if (['tnt', 'item'].includes(name)) attempt(() => c.one.clearVelocity());
    }
  }
  if (mode === 'flying' && k === 2) c.order(player, 'press startflying');
  if (!c.one || (k < 14 && !c.one.isValid)) {
    if (k === PUSH - 1) c.note(`${name}: no such actor`, []);
    return;
  }
  // It fell or settled a little: the burst is measured from where it is now.
  if (k === 14 && c.one?.isValid) {
    c.from = vec(c.one.location, c.origin);
    const { x, z } = c.one.location;
    c.charge = shoot(c, kind, x + off[0], c.origin.y + off[1] + 0.6, z + off[2], { x: 0, y: -0.25, z: 0 }, kind === WIND ? user : undefined);
  }
  if (k >= 14 && c.charge) {
    if (c.charge.isValid) c.at_ = vec(c.charge.location, c.origin);
    else {
      c.told.push([k, 'burst', c.at_]);
      c.charge = undefined;
    }
  }
  if (k >= 13) c.path.push([k, ...(c.one.isValid ? [...vec(c.one.location, c.origin), ...vec(c.one.getVelocity())] : ['gone'])]);
  for (let n = hurts.length - 1; n >= 0; n--) if (hurts[n][0] === c.one.id) c.told.push([k, 'hurt', ...hurts.splice(n, 1)[0].slice(1)]);
  if (k === PUSH - 1) c.note(`push: ${name}${mode ? ` ${mode}` : ''} by ${kind} at ${off}`, { from: c.from, path: c.path, told: c.told });
};
PLAYERS.forEach((player, i) => {
  scenarios[`push ${i}`] = {
    origin: [SPOTS[i][0], -60, SPOTS[i][1]],
    ticks: total[i] + 5,
    build(c) {
      sweep(c);
      stand(c, player);
    },
    each(c, t) {
      let n = starts[i].findLastIndex((start) => start <= t);
      const round = own[i][n];
      if (!round || t >= total[i]) return;
      const k = t - starts[i][n];
      if (k === 0) {
        c.path = [];
        c.told = [];
        c.mark(`round ${n}`);
      }
      (round.fall ? falls : pushes)(c, k, round, player);
    },
  };
});
