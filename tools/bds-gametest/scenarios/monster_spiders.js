// Leaps and bites of the spider and the cave spider. A chase cannot begin in the air and holds the legs once it
// runs, so what leaps is a spider that takes its target while it falls: here one after another is dropped.
const rules = { naturalRegeneration: false };
const night = 18000;
const kinds = ['spider', 'cave_spider'];

const steady = (a, at, options) => {
  const player = a.player(at, options);
  player.addEffect('resistance', 20000, { amplifier: 10, showParticles: false });
  return player;
};

export const scenarios = {
  // Four at a time, one on each side, gone when they land. Slow falling only keeps them longer in one distance.
  ...Object.fromEntries(kinds.flatMap((kind) => [1, 2, 3, 4, 5].flatMap((far) => [false, true].map((slow) => [`${kind} dropped ${far} away${slow ? ' slowly' : ''}`, {
    time: night, rules, repeat: 2, ticks: 900, size: [14, 14, 14],
    run: async (a) => {
      const home = [6, 0, 6];
      const player = steady(a, home);
      for (let round = 0; a.t < 860; round++) {
        player.teleport(a.middle(home));
        const up = slow ? 3 + (round % 3) : 3 + (round % 5);
        const mobs = [[far, 0], [-far, 0], [0, far], [0, -far]].map(([x, z]) => a.spawn(kind, [6 + x, up, 6 + z]));
        if (slow) for (const mob of mobs) mob.addEffect('slow_falling', 200, { showParticles: false });
        await a.wait(slow ? 24 : 14);
        for (const mob of mobs) if (mob.isValid) mob.remove();
        await a.wait(1);
      }
    },
  }])))),
  // On the ground: does it ever leap, how close does it come, how often does it bite?
  ...Object.fromEntries(kinds.flatMap((kind) => [1, 2, 3, 4, 5].map((far) => [`${kind} walking from ${far}`, {
    time: night, rules, ticks: 700,
    run: async (a) => {
      const home = [3, 0, 8];
      const player = steady(a, home);
      for (let i = 0; i < 10; i++) {
        player.teleport(a.middle(home));
        const mob = a.spawn(kind, [3 + far, 0, 8]);
        await a.wait(65);
        if (mob.isValid) mob.remove();
        await a.wait(2);
      }
    },
  }]))),
};
