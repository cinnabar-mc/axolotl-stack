// Phantoms: how they circle, dive, bite and shun cats. The place is 48 x 48 without walls and the player stands in its
// middle on a platform, at the height of the world the scenario names: a phantom keeps to heights of the world.
const night = { time: 18000, rules: { naturalRegeneration: false }, walls: false };
const FLOOR = -60;
const MID = 24;

// The player never dies of it: every bite is healed after it was read.
const heal = (a) => {
  for (const player of a.players) {
    const health = player.getComponent('minecraft:health');
    if (health && health.currentValue < 20) health.setCurrentValue(20);
  }
};

// `at`: the height of the player's feet. The rest of an arena counts from there.
const hunt = ({ at = 80, up = 25, mode = 'Survival', before, each, build, alone, ...more } = {}) => {
  const y = at - FLOOR;
  return {
    ...night, ticks: 1200, size: [48, y + 60, 48], ...more,
    build: (a) => {
      if (!alone && y > 0) a.fill([MID - 5, y - 1, MID - 5], [MID + 5, y - 1, MID + 5], 'barrier');
      build?.(a, y);
    },
    each: (a) => {
      heal(a);
      each?.(a, y);
    },
    run: async (a) => {
      if (!alone) a.player([MID, y, MID], { mode });
      before?.(a, y);
      a.spawn('phantom', [MID, y + up, alone ? MID : MID + 8], { label: 'phantom' });
    },
  };
};

// A cat held in one place, so far beside the player.
const cat = (away, kind = 'cat') => hunt({
  repeat: 3,
  before: (a, y) => { a.cat = a.spawn(kind, [MID + away, y, MID], { label: 'cat' }); },
  each: (a, y) => { if (a.cat?.isValid) a.cat.teleport(a.middle([MID + away, y, MID])); },
});

const roof = (reach) => (a, y) => a.fill([MID - reach, y + 3, MID - reach], [MID + reach, y + 3, MID + reach], 'stone');
const box = (block) => (a, y) => {
  a.fill([MID - 2, y, MID - 2], [MID + 2, y + 3, MID + 2], block);
  a.fill([MID - 1, y, MID - 1], [MID + 1, y + 2, MID + 1], 'air');
};

export const scenarios = {
  hunt: hunt({ repeat: 6 }),
  // How often one dives again.
  long: hunt({ repeat: 12, ticks: 4000 }),
  'hunt Easy': hunt({ repeat: 2, difficulty: 'Easy' }),
  'hunt Hard': hunt({ repeat: 2, difficulty: 'Hard' }),
  creative: hunt({ repeat: 2, mode: 'Creative', ticks: 600 }),
  // Where they circle, by the height of the world.
  ...Object.fromEntries([-60, -20, 20, 50, 63, 120].map((at) => [`hunt at ${at}`, hunt({ at, repeat: 2 })])),
  ...Object.fromEntries([-30, 0, 30, 60, 100, 160].map((at) => [`idle at ${at}`, hunt({ at, up: 0, alone: true, repeat: 2, ticks: 900 })])),
  // Over ground of another height: a platform so far over the flat world's, or terrain (`terrain_run.py`).
  ...Object.fromEntries([20, 60, 120].map((h) => [`over ${h}`, hunt({
    at: 200, up: 0, alone: true, repeat: 2, ticks: 700,
    build: (a) => a.fill([-2, h - 1, -2], [49, h - 1, 49], 'stone'),
  })])),
  ground: hunt({
    at: 230, up: 0, alone: true, repeat: 12, ticks: 600,
    before: (a) => a.note('top', a.dimension.getTopmostBlock(a.middle([MID, 0, MID]))?.location.y),
  }),
  'roof small': hunt({ repeat: 3, build: roof(2) }),
  'roof wide': hunt({ repeat: 3, build: roof(12) }),
  // Closed in on every side: is it seen, and dived at?
  'glass box': hunt({ repeat: 2, build: box('glass') }),
  'stone box': hunt({ repeat: 2, build: box('stone') }),
  ...Object.fromEntries([0, 5, 10, 15, 17, 20].map((away) => [`cat ${away}`, cat(away)])),
  'ocelot 5': cat(5, 'ocelot'),
};
