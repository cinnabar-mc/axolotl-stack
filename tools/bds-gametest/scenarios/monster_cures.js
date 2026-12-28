// The cure of a zombie villager: how long with how many beds and bars around, and what the villager is like after.
const sides = [[2, 2], [13, 2], [2, 13], [13, 13]];
const cured = (kind, count) => ({
  ticks: 6200, rules: { naturalRegeneration: false }, time: 18000, repeat: 5, size: [16, 5, 16],
  build: (a) => {
    for (const [x, z] of sides) {
      a.fill([x - 1, 0, z - 1], [x + 1, 1, z + 1], 'barrier');
      a.fill([x, 0, z], [x, 1, z], 'air');
      let left = count;
      for (let y = 2; y < 4; y++) for (let dx = -2; dx <= 2; dx++) for (let dz = -2; dz <= 1; dz++)
        if (left-- > 0) a.set([x + dx, y, z + dz], kind);
    }
  },
  run: async (a) => {
    for (const [n, [x, z]] of sides.entries()) {
      const mob = await a.grown('zombie_villager_v2', [x, 0, z], { label: `patient${n}` });
      mob.getComponent('minecraft:health').setCurrentValue(7);
      a.wear(mob, 'Head', 'iron_helmet');
      a.wear(mob, 'Mainhand', 'iron_sword');
      mob.addEffect('weakness', 400);
      if (n === 0) mob.nameTag = 'Patient';
    }
    const player = a.player([8, 0, 8]);
    await a.wait(2);
    for (const label of a.labels.values()) void label;
    for (const mob of a.dimension.getEntities({ type: 'minecraft:zombie_villager_v2', location: a.at([0, -1, 0]), volume: { x: 16, y: 6, z: 16 } })) {
      a.hold(player, 'golden_apple');
      a.note('fed', [a.labels.get(mob.id), player.interactWithEntity(mob)]);
      await a.wait(2);
    }
    player.disconnect();
    a.players = [];
    await a.wait(6000);
  },
});

export const scenarios = {
  'no help': cured('iron_bars', 0),
  '1 bar': cured('iron_bars', 1),
  '14 bars': cured('iron_bars', 14),
  '40 bars': cured('iron_bars', 40),
  '14 beds': cured('bed', 14),
};
