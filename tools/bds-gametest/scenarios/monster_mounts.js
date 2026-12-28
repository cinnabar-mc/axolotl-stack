// How near a young husk must come to get on: mounts of every width, starts a twentieth of a block apart.
// The husk has no start delay, so each arena is one ride.
const rules = { naturalRegeneration: false };
const mounts = ['chicken', 'cat', 'ocelot', 'wolf', 'sheep', 'cow', 'cave_spider', 'spider', 'panda', 'horse', 'zombie_horse'];

export const scenarios = {
  ...Object.fromEntries(mounts.flatMap((mount) => [0, 1, 2, 3, 4].map((n) => [`husk rides a ${mount} from ${n}`, {
  time: 18000, rules, ticks: 60, size: [14, 5, 5],
  build: (a) => { a.fill([10, 0, 1], [12, 3, 3], 'air'); },
  run: async (a) => {
    const one = await a.grown(mount, [10, 0, 2], { label: 'mount' });
    one.addEffect('slowness', 2000, { amplifier: 20 });
    a.home = one.location;
    a.mount = one;
    a.spawn('husk', [4 + n * 0.053, 0, 2], { label: 'baby', spawnEvent: 'minecraft:as_baby_jockey' });
  },
}]))),
  // One it sees and cannot reach until its box opens: does it give up?
  ...Object.fromEntries([['zombie', [60, 200, 340, 420, 700]], ['husk', [5, 19, 25, 60, 300]]].flatMap(([kind, times]) => times.map((late) => [`${kind} waits ${late} for a chicken in a box`, {
    time: 18000, rules, repeat: 3, size: [14, 5, 5],
    build: (a) => { a.fill([7, 0, 0], [7, 3, 4], 'glass'); a.fill([4, 0, 0], [4, 3, 4], 'glass'); a.fill([0, 0, 0], [1, 3, 4], 'glass'); },
    run: async (a) => {
      const chicken = await a.grown('chicken', [12, 0, 2], { label: 'chicken' });
      chicken.addEffect('slowness', 20000, { amplifier: 20 });
      a.spawn(kind, [2, 0, 2], { label: 'baby', spawnEvent: 'minecraft:as_baby_jockey' });
      await a.wait(late);
      a.fill([7, 0, 0], [7, 3, 4], 'air');
      a.fill([4, 0, 0], [4, 3, 4], 'air');
      a.note('open');
      await a.wait(120);
    },
  }]))),
};
