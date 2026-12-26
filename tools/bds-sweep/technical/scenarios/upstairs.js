// M1: does a mob take a ladder to who it wants? A villager stands on a platform five blocks up; a ladder goes up to it, or stairs
// as the control. For a minute: how high the hunter got, whom it was after, and whether it reached the platform.
import { grown } from './actors.js';

export const options = { spacing: 16, columns: 8, settle: 20, first: [8, 8], time: 'midnight', rules: ['mobgriefing false', 'naturalregeneration false'] };
export const scenarios = {};
const HUNTERS = ['zombie', 'husk', 'zombie_villager_v2', 'zombie_pigman', 'vindicator', 'ravager', 'spider', 'drowned'];
for (const kind of HUNTERS)
  for (const way of ['a ladder', 'vines', 'stairs'])
    scenarios[`${kind}, ${way}`] = {
      ticks: 1210,
      build(c) {
        c.fill([-6, 0, -6], [7, 9, 7], 'glass').fill([-5, 0, -5], [6, 9, 6], 'air');
        c.fill([2, 0, -2], [6, 4, 2], 'stone');
        if (way === 'a ladder') c.run(`fill ${c.text([1, 0, -2])} ${c.text([1, 4, 2])} ladder ["facing_direction"=4]`, false);
        if (way === 'vines') c.run(`fill ${c.text([1, 0, -2])} ${c.text([1, 4, 2])} vine ["vine_direction_bits"=8]`, false);
        if (way === 'stairs') for (let i = 0; i < 4; i++) c.fill([1 - i, 0, -2], [1 - i, 3 - i, 2], 'stone');
      },
      at: {
        2(c) {
          c.prey = grown(c, 'villager_v2', { x: 2.5, y: 5, z: 0.5 });
          c.prey.addEffect('resistance', 20000, { amplifier: 255, showParticles: false });
          c.one = grown(c, kind, { x: -3.5, y: 0, z: 0.5 });
          c.one.removeEffect('slowness');
          c.top = 0;
        },
        1205(c) {
          c.note('top', Math.round(c.top * 100) / 100);
          [c.one, c.prey].forEach((e) => e.isValid && e.remove());
        },
      },
      each(c, t) {
        if (t < 3 || t > 1204 || !c.one.isValid) return;
        c.top = Math.max(c.top, c.one.location.y - c.origin.y);
        c.change('target', c.one.target?.typeId ?? 'none');
        if (c.top >= 5) c.change('is up', true);
      },
    };
