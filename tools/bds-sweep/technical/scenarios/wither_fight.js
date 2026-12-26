// The wither's fight: one player that cannot die and one wither per cell, 400 blocks apart, each at a health of its own.
// Every tick: where the wither is, its health and its target; every skull from the tick it comes to the one it is gone.
import { system, world } from '@minecraft/server';
import { shared } from './shared.js';

const { shares, hows, difficulty, ticks, still = true } = shared;
const FAR = 400;
export const NAMES = shares.map((_, i) => (i ? `Wither${i}` : 'BDSSweep'));
export const options = {
  players: NAMES, stand: NAMES.map((_, i) => [i * FAR + 0.5, -60, 0.5]), settle: 40,
  rules: ['mobgriefing false', 'naturalregeneration false', 'doimmediaterespawn true'],
};
const round = (n) => Math.round(n * 1e3) / 1e3;
const three = ({ x, y, z }) => [round(x), round(y), round(z)];
const attempt = (read) => { try { return read(); } catch (error) { return undefined; } };
const skulls = new Map();
const cells = [];
const cellOf = (x) => cells[Math.round(x / FAR)];
world.afterEvents.entitySpawn.subscribe(({ entity }) => {
  if (!entity.isValid || !entity.typeId.startsWith('minecraft:wither_skull')) return;
  const at = entity.location;
  const c = cellOf(at.x);
  if (!c) return;
  const n = (c.skulls = (c.skulls ?? 0) + 1);
  skulls.set(entity.id, { entity, c, n });
  const w = c.one?.isValid ? c.one : undefined;
  c.note('skull', [n, entity.typeId.endsWith('dangerous') ? 1 : 0, system.currentTick, three({ x: at.x - c.origin.x, y: at.y - c.origin.y, z: at.z }), three(entity.getVelocity()),
    w ? round(w.getRotation().y) : null]);
});
world.afterEvents.explosion.subscribe(({ source }) => {
  if (source?.typeId === 'minecraft:wither') cellOf(source.location.x)?.note('burst', system.currentTick);
});
export const scenarios = {};
shares.forEach((share, i) => {
  const name = NAMES[i];
  scenarios[`${difficulty} ${share} ${hows[i % hows.length]} ${shared.beside?.[i] ? ` ${shared.beside[i]}` : ''} #${i}`] = {
    origin: [i * FAR, -60, 0],
    ticks,
    build(c) {
      cells[i] = c;
      c.run(`difficulty ${difficulty}`, false);
      c.run(`gamemode survival ${name}`, false);
      c.run(`effect ${name} resistance infinite 255 true`);
      c.run(`effect ${name} health_boost infinite 100 true`);
      c.run(`effect ${name} instant_health 1 20 true`);
    },
    at: {
      0(c) {
        c.one = c.dimension.spawnEntity('minecraft:wither', c.at([12.5, 0, 0.5]));
        c.note('start', system.currentTick);
      },
    },
    each(c, t) {
      const who = c.player(name);
      if (t % 100 === 0) {
        c.mark(`t${t}`);
        c.run(`effect ${name} instant_health 1 20 true`);
      }
      if (who) {
        c.change('player', three({ x: who.location.x - c.origin.x, y: who.location.y - c.origin.y, z: who.location.z }));
        if (still && Math.hypot(who.location.x - c.origin.x - 0.5, who.location.z - 0.5) > 0.3) who.teleport(c.at([0.5, 0, 0.5]));
      }
      const w = c.one;
      if (!w?.isValid) return void c.change('wither', 'gone');
      const health = w.getComponent('minecraft:health');
      const left = Math.max(1, Math.round(health.effectiveMax * share) + (shared.beside?.[i] ?? 0));
      // Down to its share: at once, by one blow, or by a blow every ten ticks.
      const how = hows[i % hows.length];
      if (how === 'set' && t === 240 && share < 1) health.setCurrentValue(left);
      if (how !== 'set' && t >= 240 && (t - 240) % 10 === 0 && health.currentValue > left && !(how === 'blow' && t > 240))
        c.note('blow', [round(health.currentValue), w.applyDamage(Math.min(health.currentValue - left, how === 'blow' ? 1e4 : shared.blow))]);
      c.change('wither', three({ x: w.location.x - c.origin.x, y: w.location.y - c.origin.y, z: w.location.z }));
      c.change('health', round(health.currentValue));
      c.change('most', round(health.effectiveMax));
      c.change('yaw', round(w.getRotation().y));
      c.change('target', attempt(() => w.target?.typeId) ?? null);
      for (const [id, { entity, c: mine, n }] of skulls) {
        if (mine !== c) continue;
        const { x, y, z } = attempt(() => entity.isValid && entity.location) || {};
        if (x === undefined) {
          c.note('hit', n);
          skulls.delete(id);
        } else if (t % 5 === 0) c.note('fly', [n, round(x - c.origin.x), round(y - c.origin.y), round(z)]);
      }
    },
  };
});
