// B14, after `border_walls`: a border block's row stops players, cows and items at every height, but not a creative operator
// and not an arrow. Whom does it let through (operator or creative?), how far up and down, how wide is it where the block
// stands alone, and what about everything else that moves?
import { shared } from './shared.js';

export const options = { players: shared.players, stand: shared.players.map((_, i) => [30.5 + i, -60, 40.5]), settle: 40 };
export const scenarios = {};
const AT = 6;
const HEIGHTS = { '100 above': 100, '3 above': 3, '60 below': -60 };
const round = (n) => Math.round(n * 1e3) / 1e3;
const spot = (c, x, y, z) => ({ x: c.origin.x + x, y: c.origin.y + y, z: c.origin.z + z });
const place = (c, key, one) => {
  if (!one?.isValid) return c.change(key, 'gone');
  const { x, y, z } = one.location;
  c.change(key, [round(x - c.origin.x), round(y - c.origin.y), round(z - c.origin.z)]);
};
// Three corridors over one row at y 20; `alone`: one border block in the middle of the row.
const tower = (c, alone) => {
  for (const y of Object.values(HEIGHTS)) {
    c.fill([-1, y - 1, -1], [14, y + 3, 3], 'stone');
    c.fill([0, y, 0], [13, y + 2, 2], 'air');
  }
  c.fill([AT, -1, -1], [AT, -1, 3], 'stone');
  for (const z of alone ? [1] : [0, 1, 2]) c.set([AT, 0, z], 'border_block');
};
const ROLES = [['survival', true], ['creative', false], ['adventure', false], ['spectator', false], ['survival', false], ['creative', true]];
const TRIAL = 60;
const TIMES = 3;
ROLES.forEach(([mode, operator], i) => {
  const name = shared.players[i];
  const plays = Object.entries(HEIGHTS).flatMap(([height, y]) => [...Array(TIMES)].map((_, n) => [height, y, n, 1.5]));
  // Beside a border block that stands alone: the feet's z, the player is 0.6 wide.
  const beside = i === 4 ? [0.35, 0.65, 0.75, 0.95, 2.35, 2.25].map((z) => ['3 above, alone', 3, z, z]) : [];
  const all = [...plays, ...beside];
  scenarios[`${mode} ${operator ? 'operator' : 'member'}`] = {
    origin: [8, 20, 8],
    ticks: all.length * TRIAL,
    build(c) {
      if (i === 0) tower(c, false);
      if (i === 4) {
        c.origin = { x: 8, y: 20, z: 24 };
        tower(c, true);
        c.origin = { x: 8, y: 20, z: 8 };
      }
      if (operator) c.ask('console', `op ${name}`);
      c.run(`gamemode ${mode} ${name}`);
    },
    each(c, t) {
      if (t >= all.length * TRIAL) return;
      const player = c.player(name);
      const [height, y, n, z] = all[Math.floor(t / TRIAL)];
      const at = t % TRIAL;
      const lone = height.includes('alone');
      if (t === 0) c.note('is', [player.getGameMode(), player.commandPermissionLevel, player.playerPermissionLevel]);
      if (at === 0) {
        const start = spot(c, 3.5, y, z + (lone ? 16 : 0));
        c.run(`tp ${name} ${start.x} ${start.y} ${start.z} -90 0`);
        c.order(name, 'look -90 0');
      }
      if (at === 12) c.order(name, 'move 1 0');
      if (at === 52) c.order(name, 'move 0 0');
      if (at >= 10) place(c, `${height} ${n}`, player);
    },
  };
});

// Everything else that moves, 3 above the row, each once pushed along x every tick and once thrown at 1 block a tick.
scenarios.things = {
  origin: [32, 20, 8],
  ticks: shared.things.length * 50,
  build: (c) => tower(c, false),
  each(c, t) {
    const name = shared.things[Math.floor(t / 50)];
    const at = t % 50;
    if (!name) return;
    if (at === 2) c.one = c.dimension.spawnEntity(`minecraft:${name}`, spot(c, 3.5, 3.6, 1.5));
    if (at > 2) place(c, name, c.one);
    if (at > 2 && c.one?.isValid) {
      const shot = c.one.getComponent('minecraft:projectile');
      if (!shot) c.one.applyImpulse({ x: 0.08, y: 0, z: 0 });
      else if (at === 3) shot.shoot({ x: 1, y: 0.1, z: 0 });
    }
    if (at === 49 && c.one?.isValid) c.one.remove();
  },
};
