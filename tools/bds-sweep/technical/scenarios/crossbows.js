// M8: how the crossbow mobs shoot: a pillager and a piglin (in the Nether, where it stays one), held where they stand, 3 to 12 blocks
// from a mob they hate, with a plain crossbow and enchanted ones: when each arrow leaves, how fast, and what it does.
import { world } from '@minecraft/server';

export const options = { settle: 40, areas: [], rules: ['dofiretick false', 'mobgriefing false', 'naturalregeneration false'] };
const TICKS = 1300;
// The area in the Nether loads in its own time.
const NETHER = 300;
export const scenarios = {};
const arrows = [];
world.afterEvents.entitySpawn.subscribe(({ entity }) => entity.isValid && entity.typeId === 'minecraft:arrow' && arrows.push(entity));
const hurt = [];
world.afterEvents.entityHurt.subscribe(({ hurtEntity, damage, damageSource }) => hurt.push([hurtEntity.id, damage, damageSource.cause]));
const round = (n) => Math.round(n * 1e3) / 1e3;
// [shooter, its prey]: a pillager hates iron golems, a piglin wither skeletons.
const SHOOTERS = { pillager: 'iron_golem', piglin: 'wither_skeleton' };
let lane = 0;
for (const [kind, prey] of Object.entries(SHOOTERS))
  for (const far of kind === 'pillager' ? [3, 5, 7, 8, 9, 12] : [3, 5, 7])
    for (const [with_, enchant] of far !== 5 ? [['plain', '']] : [['plain', ''], ['quick charge 1', 'quick_charge 1'], ['quick charge 2', 'quick_charge 2'], ['quick charge 3', 'quick_charge 3'], ['multishot', 'multishot 1'], ['piercing 4', 'piercing 4']]) {
      const z = 8 * lane++;
      const nether = kind === 'piglin';
      const start = nether ? NETHER : 0;
      const build = (c) => c.fill([-2, -1, -2], [20, 4, 2], 'glass').fill([-1, 0, -1], [19, 3, 1], 'air');
      scenarios[`${kind}, ${far} blocks, ${with_}`] = {
        ...(nether ? { dimension: 'nether', unloaded: true, origin: [8, 100, z - 64] } : { origin: [8, -59, 8 + z], build }),
        ticks: start + TICKS,
        at: {
          ...(nether ? { [start - 20]: build } : {}),
          [start + 2](c) {
            c.prey = c.dimension.spawnEntity(`minecraft:${prey}`, c.at([far + 0.5, 0, 0.5]));
            c.prey.addEffect('slowness', 20000, { amplifier: 255, showParticles: false });
            c.prey.addEffect('weakness', 20000, { amplifier: 255, showParticles: false });
            c.prey.addEffect('regeneration', 20000, { amplifier: 10, showParticles: false });
            for (let i = 0; i < 60; i++) {
              c.one = c.dimension.spawnEntity(`minecraft:${kind}`, c.at([0.5, 0, 0.5]));
              if (!c.one.hasComponent('minecraft:is_baby')) break;
              c.one.remove();
            }
            c.one.addTag('now');
            c.run('replaceitem entity @e[tag=now] slot.weapon.mainhand 0 crossbow');
            if (enchant) c.note('enchanted', c.dimension.runCommand(`enchant @e[tag=now] ${enchant}`).successCount);
            c.one.removeTag('now');
            // It stands where it was put: how it walks is another question.
            c.one.addEffect('slowness', 20000, { amplifier: 255, showParticles: false });
          },
          [start + TICKS - 1]: (c) => [c.one, c.prey].forEach((e) => e?.isValid && e.remove()),
        },
        each(c, t) {
          if (t < start + 3) return;
          for (const arrow of [...arrows]) {
            if (!arrow.isValid) {
              arrows.splice(arrows.indexOf(arrow), 1);
              continue;
            }
            const { x, y, z: az } = arrow.location;
            if (arrow.dimension.id !== c.dimension.id || Math.abs(az - c.origin.z) > 4) continue;
            arrows.splice(arrows.indexOf(arrow), 1);
            const v = arrow.getVelocity();
            c.note('arrow', [[x - c.origin.x, y - c.origin.y, az - c.origin.z].map(round), [v.x, v.y, v.z].map(round)]);
          }
          for (const row of hurt.filter(([id]) => id === c.prey?.id)) {
            hurt.splice(hurt.indexOf(row), 1);
            c.note('hurt', [round(row[1]), row[2]]);
          }
          c.change('stands', c.one.isValid);
          c.change('prey stands', c.prey.isValid);
        },
      };
    }
options.areas = [[0, 0, 40, 8 * lane + 16]];
