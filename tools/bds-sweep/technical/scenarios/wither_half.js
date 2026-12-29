// The wither among blocks and mobs: what its bursts, dashes, hurts and skulls break and hurt, who comes at half health,
// whom it attacks, what it regains, and what it leaves. One wither a cell, 160 blocks apart, all in the air or on slabs of
// their own; what each cell asks is in `CASES`. Every cell notes the wither as `wither_fight` does.
import { system, world } from '@minecraft/server';
import { shared } from './shared.js';
import { CASES } from './wither_cases.js';

const FAR = 160;
const cases = CASES[shared.set];
export const NAMES = cases.map((_, i) => (i ? `Wither${i}` : 'BDSSweep'));
const PLAYERS = NAMES.filter((_, i) => i < 10);
export const options = {
  players: PLAYERS, stand: PLAYERS.map((_, i) => [i * FAR + 0.5, -60, 0.5]), settle: 40,
  rules: [`mobgriefing ${shared.griefing}`, 'naturalregeneration false', 'doimmediaterespawn true', ...(shared.rules ?? [])],
};
const round = (n) => Math.round(n * 1e3) / 1e3;
const attempt = (read) => { try { return read(); } catch (error) { return undefined; } };
const cells = [];
const cellOf = (x) => cells[Math.round(x / FAR)];
const at = (c, { x, y, z }) => [round(x - c.origin.x), round(y - c.origin.y), round(z)];
const skulls = new Map();
world.afterEvents.entitySpawn.subscribe(({ entity, cause }) => {
  if (!entity.isValid) return;
  const c = cellOf(entity.location.x);
  if (!c) return;
  if (entity.typeId.startsWith('minecraft:wither_skull')) {
    const n = (c.skulls = (c.skulls ?? 0) + 1);
    skulls.set(entity.id, { entity, c, n });
    c.note('skull', [n, entity.typeId.endsWith('dangerous') ? 1 : 0, system.currentTick, at(c, entity.location), at({ origin: { x: 0, y: 0 } }, entity.getVelocity())]);
  } else c.note('came', [entity.typeId.slice(10), cause, at(c, entity.location), c.stackOf(entity)]);
});
world.afterEvents.explosion.subscribe((event) => {
  const { source } = event;
  const blocks = event.getImpactedBlocks();
  const where = attempt(() => source?.location) ?? blocks[0]?.location;
  if (where) cellOf(where.x)?.note('burst', [source?.typeId.slice(10) ?? null, system.currentTick, blocks.length]);
});
world.afterEvents.entityHurt.subscribe(({ hurtEntity, damage, damageSource: { cause, damagingEntity, damagingProjectile } }) => {
  if (!hurtEntity.isValid) return;
  cellOf(hurtEntity.location.x)?.note('hurt', [hurtEntity.typeId.slice(10), round(damage), cause, damagingEntity?.typeId.slice(10) ?? null, attempt(() => damagingProjectile?.typeId.slice(10)) ?? null, round(attempt(() => hurtEntity.getComponent('minecraft:health').currentValue) ?? -1)]);
});
world.afterEvents.entityDie.subscribe(({ deadEntity, damageSource: { cause } }) => {
  const where = attempt(() => deadEntity.location);
  if (where) cellOf(where.x)?.note('died', [deadEntity.typeId.slice(10), cause]);
});
export const scenarios = {};
cases.forEach((one, i) => {
  const name = NAMES[i];
  scenarios[`${one.name} #${i}`] = {
    origin: [i * FAR, -60, 0],
    ticks: one.ticks ?? shared.ticks,
    build(c) {
      cells[i] = c;
      c.run(`difficulty ${shared.difficulty}`, false);
      c.run(`gamemode ${one.mode ?? 'survival'} ${name}`, false);
      if (!one.mortal) {
        c.run(`effect ${name} resistance infinite 255 true`);
        c.run(`effect ${name} health_boost infinite 100 true`);
        c.run(`effect ${name} instant_health 1 20 true`);
      }
      one.build?.(c, name);
    },
    each(c, t) {
      if (t === 0) c.note('start', system.currentTick);
      if (t === (one.wait ?? 0) && !one.none) c.one = c.dimension.spawnEntity('minecraft:wither', c.at(one.wither ?? [12.5, 0, 0.5]));
      const who = c.player(name);
      if (who && t % 100 === 0) {
        c.mark(`t${t}`);
        if (!one.mortal) c.run(`effect ${name} instant_health 1 20 true`);
      }
      const stand = one.stand ?? [0.5, 0, 0.5];
      if (who && !one.free) {
        const p = c.at(stand);
        if (t === 0 || Math.hypot(who.location.x - p.x, who.location.z - p.z) > 0.3 || Math.abs(who.location.y - p.y) > 2.5) who.teleport(p);
      }
      const w = c.one;
      if (w && !w.isValid) c.change('wither', 'gone');
      else if (w) {
        const health = w.getComponent('minecraft:health');
        const down = one.down;
        if (down && t >= 240 && (t - 240) % 10 === 0 && health.currentValue > down * health.effectiveMax + 0.5) w.applyDamage(shared.blow ?? 20);
        one.act?.[t]?.(c, w, health, name);
        if (w.isValid) {
          c.change('wither', at(c, w.location));
          c.change('health', round(health.currentValue));
        }
      }
      one.each?.(c, t, w, name);
      for (const [id, { entity, c: mine, n }] of skulls) {
        if (mine !== c) continue;
        const where = attempt(() => entity.isValid && entity.location);
        if (!where) {
          c.note('hit', n);
          skulls.delete(id);
        } else c.note('fly', [n, ...at(c, where)]);
      }
    },
  };
});
