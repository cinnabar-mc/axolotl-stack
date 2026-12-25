// M6: every mob beside a player: one who stands six blocks off in survival, one who hit it once, one who holds what it
// likes, one who sneaks behind a wall. Eight players, a mob each at a time: its place, yaw, target and blows each tick.
import { world } from '@minecraft/server';
import { PLACES, PLAYERS, aim, give, options as eight, ready } from './clicks.js';
import { shared } from './shared.js';

export const options = { ...eight, time: shared.time, rules: ['naturalregeneration false', 'mobgriefing false', 'dofiretick false', 'tntexplodes false'] };
const n = (v) => Math.round(v * 1e3) / 1e3;
const own = PLAYERS.map((_, i) => shared.rounds.filter((_, k) => k % PLAYERS.length === i));
const lengths = own.map((rounds) => rounds.map(([, , ticks]) => ticks + 12));
const hurts = {};
let listening = false;
const listen = () => {
  if (listening) return;
  listening = true;
  world.afterEvents.entityHurt.subscribe(({ hurtEntity, damage, damageSource }) => {
    const name = hurtEntity.typeId === 'minecraft:player' ? hurtEntity.name : hurtEntity.id;
    (hurts[name] ??= []).push([n(damage), damageSource.cause, damageSource.damagingEntity?.typeId?.slice(10) ?? '', damageSource.damagingProjectile?.typeId?.slice(10) ?? '']);
  });
};
export const scenarios = Object.fromEntries(PLAYERS.map((player, i) => [`meeting ${i}`, {
  origin: [PLACES[i][0], -60, PLACES[i][1]],
  ticks: lengths[i].reduce((a, b) => a + b, 0) + 5,
  build(c) {
    listen();
    // A pen of its own, open above.
    c.fill([-9, 0, -9], [10, 3, 10], 'glass').fill([-8, 0, -8], [9, 3, 9], 'air');
    ready(c, player);
  },
  each(c, t) {
    let k = t;
    let at = 0;
    while (at < lengths[i].length && k >= lengths[i][at]) k -= lengths[i][at++];
    const round = own[i][at];
    if (!round) return;
    const [kind, way, ticks, item] = round;
    const who = c.player(player);
    if (k === 0) {
      c.dimension.getEntities({ location: c.at([0.5, 0, 0.5]), maxDistance: 14, excludeTypes: ['minecraft:player'] }).forEach((e) => e.remove());
      c.fill([-8, 0, -8], [9, 3, 9], 'air');
      c.run(`effect ${player} clear`, false);
      c.run(`effect ${player} instant_health 1 20 true`, false);
      c.run(`effect ${player} health_boost infinite 50 true`, false);
      c.run(`tp ${player} ${c.at([0, 0, 0]).x + 0.5} ${c.origin.y} ${c.at([0, 0, -3]).z + 0.5}`);
      c.order(player, `sneak ${way === 'sneaking' ? 'on' : 'off'}`);
      if (item) give(c, player, `minecraft:${item}`, 1);
      else c.run(`clear ${player}`, false);
      aim(c, player, { yaw: 0, pitch: 10 });
      if (way === 'sneaking') c.fill([-3, 0, -1], [3, 0, -1], 'stone').fill([-3, 1, -1], [3, 1, -1], 'smooth_stone_slab');
    }
    if (k === 6) {
      c.run(`effect ${player} instant_health 1 20 true`, false);
      c.one = c.dimension.spawnEntity(`minecraft:${kind}`, c.at([0.5, 0, 3.5]));
      c.path = [];
      c.told = [];
      c.last = '';
      hurts[player] = [];
      hurts[c.one.id] = [];
    }
    if (k === 12 && way === 'hit') c.one.applyDamage(1, { cause: 'entityAttack', damagingEntity: who });
    if (k > 6 && k < ticks + 10) {
      if (c.one.isValid) {
        const { x, y, z } = c.one.location;
        // How far the player is, too: a blow pushes it off its place.
        const far = Math.hypot(x - who.location.x, z - who.location.z);
        const row = [n(x - c.origin.x), n(y - c.origin.y), n(z - c.origin.z), Math.round(c.one.getRotation().y), Math.round(far * 100) / 100];
        if (JSON.stringify(row) !== c.last) c.path.push([k - 6, ...row]);
        c.last = JSON.stringify(row);
        const target = c.one.target?.typeId?.slice(10) ?? 'none';
        if (target !== c.target) c.told.push([k - 6, 'target', target]);
        c.target = target;
      } else if (c.target !== 'gone') c.told.push([k - 6, 'gone', (c.target = 'gone')]);
      for (const blow of hurts[player].splice(0)) c.told.push([k - 6, 'hurts the player', blow]);
      for (const blow of (hurts[c.one.id] ?? []).splice(0)) c.told.push([k - 6, 'is hurt', blow]);
    }
    if (k === ticks + 10) c.note(`${kind}, ${way}`, { ...(item ? { holds: item } : {}), path: c.path, told: c.told });
  },
}]));
