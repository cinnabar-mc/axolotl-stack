// Beams, bullets, fangs and roses: the numbers of the packs of 1.26.70 as they land on a player.
// Regeneration is off so that every change of health is a hit.
const rules = { naturalRegeneration: false };

// Water two deep from wall to wall and the victim on a stone in it: glass would hide it from the beam.
const beam = (mob, victim, difficulty) => ({
  difficulty, rules, ticks: 260, repeat: 3, size: [12, 6, 12],
  build: (a) => {
    a.fill([0, 0, 0], [11, 1, 11], 'water');
    a.fill([5, 0, 1], [6, 1, 2], 'stone');
  },
  run: async (a) => {
    a.observer([1, 4, 1]);
    a.mark('beam');
    if (victim === 'player') a.player([5, 2, 1], { look: [5, 1, 9] });
    else a.spawn(victim, [5, 0, 4]);
    a.spawn(mob, [5, 0, 9], { label: 'beamer' });
  },
});

// One rose between barriers, so that nobody walks out of it.
const rose = (kind) => ({
  rules, ticks: 200, size: [5, 5, 5],
  build: (a) => {
    a.fill([1, 0, 1], [3, 3, 3], 'barrier');
    a.fill([2, 0, 2], [2, 3, 2], 'air');
    a.set([2, 0, 2], 'wither_rose');
  },
  run: async (a) => {
    if (kind === 'player') a.player([2, 0, 2]);
    else a.spawn(kind, [2, 0, 2]);
  },
});

export const scenarios = {
  ...Object.fromEntries(['Easy', 'Normal', 'Hard'].flatMap((difficulty) => ['guardian', 'elder_guardian'].map((mob) => [`${mob} on player ${difficulty}`, beam(mob, 'player', difficulty)]))),
  'shulker on player': {
    rules, ticks: 300,
    run: async (a) => {
      a.player([3, 0, 8]);
      a.spawn('shulker', [12, 0, 8]);
    },
  },
  ...Object.fromEntries([['near', 2], ['far', 9]].map(([name, distance]) => [`evoker ${name}`, {
    rules, ticks: 300,
    run: async (a) => {
      a.player([2, 0, 8]);
      a.spawn('evocation_illager', [2 + distance, 0, 8], { label: 'evoker' });
    },
  }])),
  ...Object.fromEntries(['player', 'wither_skeleton', 'skeleton', 'cow'].map((kind) => [`wither rose on ${kind}`, rose(kind)])),
};
