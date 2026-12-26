// What the Nether's mobs are heard to say as they act: play with `--observer`; `dances.py` lists the sound packets
// between the marks.
const scenarios = {};
const sturdy = (p) => { p.addEffect('minecraft:regeneration', 20000, { amplifier: 255 }); return p; };
scenarios['heard'] = {
  time: 18000, ticks: 1010, size: [40, 14, 16],
  run: async (a) => {
    a.observer([20, 10, 8]);
    a.fill([0, 14, 0], [39, 14, 15], 'barrier');
    await a.wait(60);
    const player = sturdy(a.player([4, 0, 8]));
    const scene = async (name, ticks, act) => { a.mark(name); const mobs = act(); await a.wait(ticks); for (const mob of mobs) if (mob.isValid) mob.remove(); await a.wait(5); };
    await scene('blaze', 180, () => [a.spawn('blaze', [20, 0, 8])]);
    await scene('ghast', 160, () => [a.spawn('ghast', [28, 4, 8])]);
    await scene('crossbow', 150, () => [a.spawn('piglin', [12, 0, 8], { spawnEvent: 'spawn_adult_ranged' })]);
    a.fill([10, 0, 0], [39, 0, 15], 'stone');
    a.hold(player, 'warped_fungus');
    await scene('strider tempted', 250, () => [a.spawn('strider', [11, 1, 8], { spawnEvent: 'spawn_adult' })]);
  },
};
scenarios['strider heard'] = {
  time: 18000, ticks: 900, size: [32, 8, 16],
  run: async (a) => {
    a.observer([12, 5, 8]);
    a.fill([0, 0, 0], [31, 1, 15], 'lava'); a.set([6, 1, 8], 'stone');
    const player = sturdy(a.player([6, 2, 8])); player.addEffect('minecraft:fire_resistance', 20000);
    await a.wait(60);
    a.mark('comes'); const s = a.spawn('strider', [16, 2, 8], { spawnEvent: 'spawn_adult' }); await a.wait(40);
    a.mark('tempted'); a.hold(player, 'warped_fungus'); await a.wait(400);
    a.hold(player, 'stick');
    for (let i = 0; i < 3; i++) { a.mark('hit'); player.attackEntity(s); await a.wait(100); }
  },
};
scenarios['pillager heard'] = {
  time: 18000, ticks: 260, size: [16, 6, 16],
  run: async (a) => { a.observer([8, 4, 14]); await a.wait(60); sturdy(a.player([2, 0, 8])); a.mark('pillager'); a.spawn('pillager', [12, 0, 8]); await a.wait(190); },
};
export { scenarios };
