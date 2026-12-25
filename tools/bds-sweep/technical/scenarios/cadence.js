// M2: how often a viewer hears of each moving actor, by its distance: every kind let go 40 blocks up, 20, 40 and 60 blocks
// from a still creative player, pushed a little every tick so that what hovers moves too. The answer is in the player's
// packets (`backlog_tables.py cadence`): each tick has a mark.
import { ItemStack } from '@minecraft/server';
import { shared } from './shared.js';

const P = 'BDSSweep';
export const options = { players: [P], stand: [[0.5, -60, 0.5, 0, 0]], settle: 60, time: 'midnight', areas: [] };
const LENGTH = 44;
const WAVE = 15;
const waves = [];
for (let i = 0; i < shared.kinds.length; i += WAVE) waves.push(shared.kinds.slice(i, i + WAVE));
export const scenarios = {
  cadence: {
    origin: [0, -60, 0],
    unloaded: true,
    ticks: waves.length * LENGTH + 10,
    build: (c) => c.run(`gamemode creative ${P}`, false),
    each(c, t) {
      c.run(`tellraw ${P} {"rawtext":[{"text":"bds-sweep:mark tick ${t} ;"}]}`, false);
      const wave = waves[Math.floor(t / LENGTH)];
      const k = t % LENGTH;
      if (k === 0) {
        (c.all ?? []).forEach(([, one]) => one.isValid && one.remove());
        c.all = [];
        wave?.forEach((kind, i) => {
          for (const far of [20, 40, 60]) {
            const at = { x: far + 0.5, y: -20, z: -29.5 + 4 * i };
            try {
              const one = kind === 'item' ? c.dimension.spawnItem(new ItemStack('minecraft:stone', 1), at) : c.dimension.spawnEntity(`minecraft:${kind}`, at);
              one.nameTag = `${kind} ${far}`;
              c.all.push([kind, one]);
              c.note('made', [kind, far]);
            } catch (error) {
              // What nobody can summon comes out of a structure (`actors` of cadence.py).
              try {
                c.dimension.runCommand(`structure load tech:${kind} ${far} -20 ${Math.floor(at.z)}`);
                const [one] = c.dimension.getEntities({ type: `minecraft:${kind}`, location: at, maxDistance: 3 });
                if (!one) throw new Error('loaded, and not there');
                c.all.push([kind, one]);
                c.note('made', [kind, far]);
              } catch (refusal) {
                if (far === 20) c.note('refused', [kind, `${refusal}`.slice(0, 90)]);
              }
            }
          }
        });
        return;
      }
      for (const [kind, one] of c.all) {
        try {
          // Nothing pushes these.
          if (['ender_crystal', 'cushion', 'area_effect_cloud'].includes(kind)) one.teleport({ ...one.location, z: one.location.z + 0.05 });
          one.applyImpulse({ x: 0, y: 0, z: k % 8 < 4 ? 0.03 : -0.03 });
        } catch (error) {
          // It is gone, or nothing pushes it.
        }
      }
    },
  },
};
