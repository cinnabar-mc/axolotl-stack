// Bats: hanging, waking, flying.
const quiet = { rules: { naturalRegeneration: false } };
const cave = { ...quiet, size: [12, 3, 12], build: (a) => a.fill([-1, 3, -1], [12, 3, 12], 'stone') };

export const scenarios = {
  cave: { ...cave, ticks: 1200, repeat: 16, run: async (a) => { a.spawn('bat', [5, 1, 5], { label: 'bat' }); } },
  // A player comes a quarter of a block closer every 10 ticks.
  ...Object.fromEntries(['Survival', 'Creative', 'Spectator'].map((mode) => [`near ${mode}`, {
    ...cave, repeat: 4, ticks: 420,
    run: async (a) => {
      a.spawn('bat', [2, 2, 2], { label: 'bat' });
      const player = a.player([10, 0, 2], { mode });
      for (let away = 8; away > 0.5; away -= 0.25) {
        player.teleport(a.at([2.5 + away, 0, 2.5]));
        await a.wait(10);
      }
    },
  }])),
  'roof goes': { ...cave, repeat: 4, ticks: 200, run: async (a) => { a.spawn('bat', [5, 2, 5], { label: 'bat' }); await a.wait(100); a.fill([-1, 3, -1], [12, 3, 12], 'air'); a.note('open'); } },
  hurt: { ...cave, repeat: 4, ticks: 200, run: async (a) => { const bat = a.spawn('bat', [5, 2, 5], { label: 'bat' }); await a.wait(100); a.note('hurt', bat.applyDamage(1)); } },
  open: { ...quiet, repeat: 6, ticks: 1200, size: [32, 24, 32], run: async (a) => { a.spawn('bat', [16, 10, 16], { label: 'bat' }); } },
};
