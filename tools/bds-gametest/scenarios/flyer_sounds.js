// What only packets tell: who dances (an actor flag) and what a parrot says. Play it with `--observer`, one arena at a time.
const quiet = { rules: { naturalRegeneration: false } };

// A row of held animals beside a jukebox, so far from the middle of it.
const dance = (kind, places, late, { hand = false, moves } = {}) => ({
  ...quiet, size: [32, 6, 16], ticks: 320,
  build: (a) => a.set([4, 0, 8], 'jukebox'),
  each: (a) => a.pins?.forEach(([one, at]) => one.isValid && one.teleport(at)),
  run: async (a) => {
    a.observer([4, 3, 3]);
    a.pins = places.map((away) => [a.spawn(kind, [4, 1, 8], { label: `${kind} ${away}` }), a.at([4.5 + away, 0, 8.5])]);
    for (const [one] of a.pins) one.addTag('held');
    const player = a.block([4, 0, 8]).getComponent('minecraft:record_player');
    await a.wait(40);
    // By a player's hand, or by the script.
    const user = hand && a.player([4, 0, 10]);
    if (user) {
      a.hold(user, 'music_disc_13');
      await a.wait(5);
    }
    a.mark('on');
    if (user) a.note('used', user.interactWithBlock(a.at([4, 0, 8]), 'South'));
    else player.setRecord('minecraft:music_disc_13', true);
    await a.wait(60);
    a.note('plays', player.getRecord()?.typeId ?? null);
    if (moves) {
      a.mark('moves');
      for (const pin of a.pins) pin[1] = a.at([4.5 + moves, 0, 8.5]);
      await a.wait(60);
    }
    if (late) {
      a.mark('late');
      a.pins.push([a.spawn(kind, [4, 1, 9], { label: `${kind} late` }), a.at([4.5, 0, 10.5])]);
      await a.wait(60);
    }
    a.mark('off');
    player.ejectRecord();
  },
});

// Parrots held at `away` blocks from a caged zombie: twenty a place, for what is drawn.
const imitate = (away, mob = 'zombie', ticks = 1000) => ({
  ...quiet, size: [32, 6, 16], ticks, difficulty: 'Normal', time: 18000,
  each: (a) => a.pins?.forEach(([one, at]) => one.isValid && one.teleport(at)),
  run: async (a) => {
    a.observer([8, 4, 2]);
    await a.wait(20);
    a.mark(`imitate ${away}`);
    a.pins = [[a.spawn(mob, [3, 0, 8], { label: 'heard' }), a.middle([3, 0, 8])]];
    for (let i = 0; i < 40; i++) a.pins.push([a.spawn('parrot', [3 + away, 0, 8], { label: `parrot${i}` }), a.middle([3 + away, 0, 8])]);
  },
});

export const scenarios = {
  'dance parrot': dance('parrot', [1, 2, 2.5, 2.9, 3.1, 3.4, 3.6, 4, 5, 6, 8, 10, 12], true),
  'dance allay': dance('allay', [1, 3, 5, 7, 9, 9.9, 10.1, 11, 12, 15, 16.5, 20], true),
  'dance parrot by hand': dance('parrot', [1, 2, 2.9, 3.1, 4, 5, 8, 11], false, { hand: true }),
  'dance allay by hand': dance('allay', [1, 5, 9.9, 10.1], true, { hand: true }),
  'dance allay leaves': dance('allay', [2], false, { moves: 14 }),
  'dance parrot leaves': dance('parrot', [2], false, { hand: true, moves: 14 }),
  'dance allay comes': dance('allay', [14], false, { moves: 2 }),
  'imitate 5': imitate(5),
  'imitate 15': imitate(15),
  'imitate 19': imitate(19),
  'imitate 21': imitate(21),
  'imitate cow': imitate(5, 'cow', 600),
  // Free ones, half of them tame, among monsters that live.
  'imitate free': {
    ...quiet, size: [16, 6, 16], ticks: 1500, time: 18000,
    run: async (a) => {
      a.observer([8, 4, 2]);
      await a.wait(20);
      a.mark('imitate free');
      const owner = a.player([1, 0, 1], { mode: 'Creative' });
      for (const mob of ['zombie', 'creeper', 'skeleton', 'spider']) a.spawn(mob, [12, 0, 12], { label: mob });
      for (let i = 0; i < 40; i++) {
        const parrot = a.spawn('parrot', [4 + (i % 8), 1, 8], { label: `parrot${i}` });
        if (i % 2) parrot.getComponent('minecraft:tameable').tame(owner);
      }
    },
  },
};
