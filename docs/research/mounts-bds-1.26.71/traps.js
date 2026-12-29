// Skeleton horse traps: how near a player must be, who comes, in what gear. `storm` counts what lightning leaves.
import { attempt, save, spot } from './lib.js';

const trap = (distance, { mode = 'Survival', difficulty = 'Normal', up = 0 } = {}) => ({
  difficulty, time: 14000, size: [32, 16, 32],
  run: async (a) => {
    const horse = a.spawn('skeleton_horse', [8, 0, 8], { label: 'trap', spawnEvent: 'minecraft:set_trap' });
    horse.teleport(a.middle([8, 0, 8]));
    await a.wait(20);
    const player = a.player([8 + distance, up, 8], { mode });
    let sprung = null;
    for (let i = 0; i < 60 && sprung === null; i++) {
      const near = a.dimension.getEntities({ type: 'minecraft:skeleton', location: a.at([-8, -2, -8]), volume: { x: 48, y: 30, z: 48 } });
      if (near.length) sprung = a.t;
      else await a.wait(1);
    }
    a.note('sprung', [distance, sprung, attempt(() => spot(a, horse, 2)), spot(a, player, 2)]);
    if (sprung === null) return;
    save(a, `trap${a.serial}`, [0, 0, 0], [31, 12, 31]);
    const read = () => a.dimension.getEntities({ location: a.at([-8, -2, -8]), volume: { x: 48, y: 30, z: 48 } }).filter((e) => e.typeId !== 'minecraft:player')
      .map((e) => [e.typeId.slice(10), spot(a, e, 3), Object.values(e.getVelocity()).map((v) => Math.round(v * 1e3) / 1e3), attempt(() => Boolean(e.getComponent('minecraft:riding')))]);
    for (let i = 0; i < 4; i++) (a.note('there', read()), await a.wait(1));
    await a.wait(40);
    a.note('fire', attempt(() => a.block([8, 0, 8]).typeId));
  },
});
export const scenarios = {
  ...Object.fromEntries([5, 8, 9, 10, 11, 12, 14].map((d) => [`at ${d}`, trap(d)])),
  'at 9.93': trap(9.93), 'at 9.99': trap(9.99), 'above 9': trap(3, { up: 9 }),
  creative: trap(4, { mode: 'Creative' }), spectator: trap(4, { mode: 'Spectator' }),
  'gear Normal': { ...trap(5), repeat: 6 }, 'gear Hard': { ...trap(5, { difficulty: 'Hard' }), repeat: 8 },
};
