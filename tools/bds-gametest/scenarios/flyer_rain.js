// Bees in the rain. The weather is the whole world's: play this file alone. It rains from tick 100 to tick 1000.
const quiet = { rules: { naturalRegeneration: false } };
const HIVE = [12, 1, 8];
const weather = async (a, first) => {
  await a.wait(100 - a.t);
  if (first) a.run('weather rain 100000');
  a.note('rain');
  await a.wait(1000 - a.t);
  if (first) a.run('weather clear 100000');
  a.note('clear');
};
const place = (first, then) => ({
  ...quiet, repeat: first ? 1 : 6, ticks: 1500, blocks: [HIVE, HIVE],
  build: (a) => a.set(HIVE, 'beehive', { direction: 1, honey_level: 0 }),
  run: async (a) => {
    const bee = a.spawn('bee', [4, 1, 8], { label: 'bee', spawnEvent: 'minecraft:spawn_adult' });
    await a.wait(2);
    then?.(bee);
    await weather(a, first);
  },
});

export const scenarios = {
  first: place(true),
  // Out when it starts.
  outside: place(false),
  // In since before: its 600 ticks end while it rains.
  inside: place(false, (bee) => bee.triggerEvent('find_hive_event')),
};
