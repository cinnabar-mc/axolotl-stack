// Phantoms over players who do not sleep. Play it with
// `--change entities/player.json days_until_insomnia 0`: no day awake is asked for, for 72,000 ticks are an hour. Everything else is as BDS ships it.
// Sea level is at 63, the harness's floor at -60: a platform lifts the player.
import { world } from '@minecraft/server';

const rules = { doInsomnia: true, doMobSpawning: true, naturalRegeneration: false };
const LONG = 62000;
const base = { time: 18000, rules, size: [16, 176, 16], walls: false, ticks: 7300, difficulty: 'Hard' };

const awake = ({ y = 70, mode = 'Survival', roof, ...more } = {}) => {
  const floor = y + 60;
  return {
    ...base, ...more,
    build: (a) => {
      a.fill([3, floor - 1, 3], [12, floor - 1, 12], 'barrier');
      if (roof) a.fill([3, floor + 5, 3], [12, floor + 5, 12], roof);
    },
    run: async (a) => {
      a.awake = a.player([8, floor, 8], { mode });
      a.awake.addEffect('resistance', LONG + 1000, { amplifier: 255 });
    },
    // Counted, then taken away, so that no crowd keeps the next ones from coming.
    each: (a) => {
      for (const entity of a.dimension.getEntities({ location: a.at([8, 0, 8]), maxDistance: 220, type: 'minecraft:phantom' })) {
        const { x, z } = entity.location;
        const [lx, , lz] = a.local({ x, y: 0, z });
        if (Math.abs(lx - 8) > 40 || Math.abs(lz - 8) > 40) continue;
        a.note('phantom', [...a.local(entity.location), entity.id]);
        entity.remove();
      }
    },
  };
};

// 33 places are one wave: what BDS keeps ticking for scripts.
// Simulated players drew none in 29,000 ticks: the same with clients that logged in (`insomnia_run.py` starts them), named
// Awake0 and so on. Each gets a place of its own. Two and a half days, for just after the first one a draw by the time awake
// would seldom let one come.
const CLIENTS = [
  ['open', 70, 'Survival'], ['open', 70, 'Survival'], ['open', 70, 'Survival'], ['open', 70, 'Survival'], ['open', 70, 'Survival'],
  ['creative', 70, 'Creative'], ['roof', 70, 'Survival', 'stone'], ['low', 20, 'Survival'],
];
const client = ([, y, mode, roof], i) => {
  const place = awake({ y, mode, roof, ticks: LONG });
  return {
    ...place,
    run: async (a) => {
      const [player] = world.getPlayers({ name: `Awake${i}` });
      if (!player) throw new Error(`no Awake${i}`);
      player.setGameMode(mode);
      player.teleport(a.middle([8, y + 60, 8]));
      player.addEffect('resistance', LONG + 1000, { amplifier: 255 });
      a.note('placed');
      await a.wait(LONG - 100);
      a.note('still', [a.local(player.location), player.isValid]);
    },
  };
};

export const scenarios = {
  ...Object.fromEntries(CLIENTS.map((one, i) => [`client ${one[0]} ${i}`, client(one, i)])),
  open: awake({ repeat: 10 }),
  // With one day asked for instead of none: 24,000 ticks, and then some attempts.
  'open for a day': awake({ repeat: 12, ticks: 29000 }),
  'client beside': awake({ repeat: 20, ticks: LONG }),
  creative: awake({ repeat: 4, mode: 'Creative' }),
  spectator: awake({ repeat: 3, mode: 'Spectator' }),
  roof: awake({ repeat: 3, roof: 'stone' }),
  glass: awake({ repeat: 3, roof: 'glass' }),
  leaves: awake({ repeat: 2, roof: 'oak_leaves' }),
  'y -30': awake({ repeat: 2, y: -30 }),
  'y 20': awake({ repeat: 2, y: 20 }),
  'y 62': awake({ repeat: 2, y: 62 }),
  'y 64': awake({ repeat: 2, y: 64 }),
};
