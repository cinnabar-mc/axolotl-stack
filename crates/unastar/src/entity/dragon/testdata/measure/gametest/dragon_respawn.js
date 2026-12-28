// Four crystals on the exit portal of the real End; the arena in the Overworld only keeps the notes.
import { Direction, ItemStack, system, world } from '@minecraft/server';
import { spawnSimulatedPlayer } from '@minecraft/server-gametest';
const RUNS = [{ ticks: 40 }, {}, { hit: 60 }, { hit: 250 }, { hit: 560 }, { away: [60, 260], ticks: 960 }];
export const scenarios = {
  respawn: {
    ticks: 6900,
    rules: { doMobSpawning: true, mobGriefing: true },
    run: async (a) => {
      const end = world.getDimension('the_end');
      const all = (type) => end.getEntities({ type: `minecraft:${type}` });
      const three = ({ x, y, z }) => [x, y, z].map((n) => Math.round(n * 100) / 100);
      const command = (text) => { try { return end.runCommand(text).successCount; } catch (error) { return `${error}`; } };
      const who = spawnSimulatedPlayer({ x: 0.5, y: 90, z: 20.5, dimension: end }, 'Summoner', 'Survival');
      for (const effect of ['resistance', 'slow_falling', 'fire_resistance']) who.addEffect(effect, 2000000, { amplifier: effect === 'slow_falling' ? 0 : 255 });
      for (let i = 0; i < 400 && !(all('ender_dragon').length && all('ender_crystal').length >= 10); i++) {
        if (i % 20 === 0) who.teleport({ x: 0.5, y: 90, z: i % 80 < 40 ? 30.5 : -30.5 }, { dimension: end });
        await a.wait(1);
      }
      a.note('area', command('tickingarea add -80 0 -80 79 0 79 middle true'));
      a.note('ready', [all('ender_dragon').length, all('ender_crystal').length]);
      const tops = all('ender_crystal').map((one) => three(one.location).map(Math.floor));
      const at = (x, y, z) => { try { return end.getBlock({ x, y, z })?.typeId.slice(10); } catch { return 'unloaded'; } };
      let top = 66;
      const last = new Map();
      const change = (key, value) => { const text = JSON.stringify(value); if (last.get(key) !== text) { last.set(key, text); a.note(key, value); } };
      const read = () => {
        change('portal', at(1, top, 0));
        change('dragons', all('ender_dragon').length);
        change('rim', all('ender_crystal').filter(({ location: { x, y, z } }) => y < top + 3 && Math.hypot(x, z) < 6).length);
        change('towers', all('ender_crystal').filter(({ location: { y } }) => y >= 74).length);
        tops.forEach(([x, y, z], i) => change(`tower ${i}`, [at(x, y - 1, z), at(x, y - 6, z)]));
        change('gateways', [[96, 75, 0], [-91, 75, -29]].map(([x, y, z]) => at(x, y, z)));
      };
      const go = async (ticks, each) => { for (let t = 0; t < ticks; t++) { read(); each?.(t); await a.wait(1); } };
      for (const [n, one] of RUNS.entries()) {
        a.note('run', one);
        who.teleport({ x: 12.5, y: 90, z: 12.5 }, { dimension: end });
        all('ender_dragon').forEach((other) => other.kill());
        await go(230);
        for (let y = 50; y < 90; y++) if (at(1, y, 0) === 'end_portal') top = y;
        a.note('top', [top, at(3, top, 0), at(0, top + 4, 0)]);
        const rim = top;
        for (const [x, z] of [[3, 0], [-3, 0], [0, 3], [0, -3]]) {
          who.teleport({ x: x * 1.8 + 0.5, y: rim + 1.5, z: z * 1.8 + 0.5 }, { dimension: end });
          who.setItem(new ItemStack('minecraft:end_crystal', 4), 0, true);
          const count = () => all('ender_crystal').filter(({ location: { x, y, z } }) => y < top + 3 && Math.hypot(x, z) < 6).length;
          const had = count();
          for (let k = 0; k < 8 && count() === had; k++) {
            await go(12);
            who.useItemInSlotOnBlock(0, { x, y: rim, z }, Direction.Up, { x: 0.5, y: 1, z: 0.5 });
            await a.wait(1); read();
          }
          a.note('placed', [x, z, count()]);
        }
        a.note('T0');
        who.teleport({ x: 20.5, y: 90, z: 20.5 }, { dimension: end });
        await go(one.ticks ?? 660, (t) => {
          if (t === one.hit) {
            const near = all('ender_crystal').find(({ location: { x, y, z } }) => y < top + 3 && Math.hypot(x, z) < 6);
            a.note('break', near?.applyDamage(1, { cause: 'entityAttack', damagingEntity: who }) ?? null);
          }
          if (t === one.away?.[0]) { a.note('leaves'); who.teleport({ x: 100.5, y: -50, z: 100.5 }, { dimension: world.getDimension('overworld') }); }
          if (t === one.away?.[1]) { a.note('returns'); who.teleport({ x: 20.5, y: 90, z: 20.5 }, { dimension: end }); }
        });
        for (const other of all('ender_crystal')) if (other.location.y < top + 3) other.remove();
      }
    },
  },
};
