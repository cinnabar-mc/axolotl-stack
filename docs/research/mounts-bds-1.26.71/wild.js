// A wild mount's run with a player on it, on open ground; what food does for one that is hurt.
import { attempt, board, has, rider, save, spot, value } from './lib.js';

const KINDS = ['horse', 'donkey', 'mule', 'llama', 'zombie_horse'];
const run = (kind) => ({
  size: [64, 6, 64], walls: false, repeat: 2,
  run: async (a) => {
    await Promise.all([[16, 16], [16, 48], [48, 16], [48, 48], [32, 32]].map(async ([x, z], n) => {
      const mount = await a.grown(kind, [x, 0, z], { label: 'mount' });
      const player = a.player([x, 0, z - 2]);
      await a.wait(10);
      for (let ride = 0; ride < 6 && !has(mount, 'is_tamed'); ride++) {
        board(mount, player);
        const path = [];
        await a.wait(1);
        while (rider(mount) && !has(mount, 'is_tamed')) (path.push(spot(a, mount, 3)), await a.wait(1));
        a.note('run', [n, ride, value(mount, 'movement'), path]);
        await a.wait(10);
      }
    }));
  },
});
const count = (player) => attempt(() => player.getComponent('minecraft:inventory').container.getItem(0)?.amount) ?? 0;
const hurt = (kind, food, by) => ({
  time: 14000,
  run: async (a) => {
    const player = a.player([2, 0, 2]);
    const mount = await a.grown(kind, [8, 0, 8], { label: 'mount' });
    await a.wait(5);
    const hp = () => value(mount, 'health');
    const all = [[0, 0, 0], [15, 5, 15]];
    const full = hp();
    if (by) mount.applyDamage(by);
    await a.wait(15);
    for (let i = 0; i < 6; i++) {
      a.hold(player, a.item(food, 10));
      const before = hp();
      save(a, `hurt${a.serial}n${i}a`, ...all);
      player.interactWithEntity(mount);
      await a.wait(2);
      save(a, `hurt${a.serial}n${i}b`, ...all);
      a.note('fed', [full, before, hp(), 10 - count(player), rider(mount)]);
      attempt(() => mount.getComponent('minecraft:rideable').ejectRiders());
      await a.wait(10);
    }
  },
});
// A mob on a wild mount: does it throw a mob?
const jockey = (kind, mob) => ({
  time: 14000,
  run: async (a) => {
    const mount = await a.grown(kind, [8, 0, 8], { label: 'mount' });
    const who = a.spawn(mob, [6, 0, 6], { label: 'rider' });
    await a.wait(1);
    who.triggerEvent('minecraft:as_baby');
    await a.wait(5);
    a.note('sat', attempt(() => mount.getComponent('minecraft:rideable').addRider(who)));
    for (let i = 0; i < 300 && (i < 3 || rider(mount)); i++) await a.wait(1);
    a.note('left after', a.t);
  },
});
export const scenarios = {
  ...Object.fromEntries(['horse', 'donkey', 'mule', 'zombie_horse'].map((k) => [`jockey ${k}`, jockey(k, 'zombie')])),
  ...Object.fromEntries(KINDS.map((k) => [`run ${k}`, run(k)])),
  'hurt horse wheat': hurt('horse', 'wheat', 5), 'hurt horse golden_apple': hurt('horse', 'golden_apple', 5), 'hurt horse hay': hurt('horse', 'hay_block', 12),
  'hurt donkey sugar': hurt('donkey', 'sugar', 3), 'hurt llama wheat': hurt('llama', 'wheat', 3), 'hurt llama hay': hurt('llama', 'hay_block', 12),
  'hurt zombie_horse': hurt('zombie_horse', 'red_mushroom', 5), 'whole zombie_horse': hurt('zombie_horse', 'red_mushroom', 0),
  'whole horse wheat': hurt('horse', 'wheat', 0),
};
