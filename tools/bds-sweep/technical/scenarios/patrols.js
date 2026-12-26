// Patrols (M13): at night around a player on a flat world, a try every five seconds (`patrols.py`). Each patrol that comes: when, how many, where from the
// player, who leads it, what they hold and wear; the first three are followed for 1,500 ticks, the others go after 60.
import { system, world } from '@minecraft/server';

const P = 'BDSSweep';
export const options = { players: [P], stand: [[8.5, -60, 8.5]], settle: 20, time: 'midnight', areas: [], rules: ['domobspawning true', 'mobgriefing false'] };
const born = [];
world.afterEvents.entitySpawn.subscribe(({ entity, cause }) => born.push([entity, cause, system.currentTick]));
const round = (value) => Math.round(value * 100) / 100;
const held = (e) => ['Mainhand', 'Offhand', 'Head'].map((slot) => e.getComponent('minecraft:equippable')?.getEquipment(slot)?.typeId.slice(10) ?? '');
const from = (e, at) => [round(e.location.x - at.x), round(e.location.y - at.y), round(e.location.z - at.z)];
export const scenarios = {
  patrols: {
    origin: [8, -60, 8],
    ticks: 9000,
    build(c) {
      c.run(`gamemode survival ${P}`);
      c.run(`effect ${P} resistance infinite 255 true`);
      c.groups = [];
    },
    each(c, t) {
      const at = c.player(P)?.location;
      if (!at) return;
      const here = [];
      for (const [e, cause] of born.splice(0)) {
        if (!e.isValid || e.typeId === 'minecraft:player') continue;
        if (e.typeId !== 'minecraft:pillager') {
          // What else a night brings; it is not asked for here.
          if (!['minecraft:arrow', 'minecraft:item'].includes(e.typeId)) e.remove();
          continue;
        }
        here.push([e, cause]);
      }
      if (here.length) {
        c.groups.push({ since: t, mobs: here.map(([e]) => e), followed: c.groups.length < 3 });
        c.note('patrol', here.map(([e, cause]) => [cause, ...from(e, at), !!e.getComponent('minecraft:is_illager_captain'), ...held(e)]));
      }
      for (const group of c.groups) {
        const age = t - group.since;
        const alive = group.mobs.filter((e) => e.isValid);
        if (group.followed && age % 20 === 0 && age <= 1500) c.note(`patrol of ${group.since}`, alive.map((e) => [round(e.location.x - c.origin.x), round(e.location.y - c.origin.y), round(e.location.z - c.origin.z), e.target?.name ?? '']));
        if (age === (group.followed ? 1500 : 60)) alive.forEach((e) => e.remove());
      }
    },
  },
};
