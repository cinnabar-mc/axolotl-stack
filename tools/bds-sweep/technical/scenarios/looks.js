// M6: every mob in a pen of three by three beside a player, eight pens around each of eight players: 600 ticks with the player in creative mode,
// 600 with it a spectator, whom nobody sees. A script is not told of heads: the client's packets are (`backlog_tables.py looks`);
// the rows here say which pen holds what, and when.
import { grown } from './actors.js';
import { shared } from './shared.js';

const PLAYERS = ['BDSSweep', ...[1, 2, 3, 4, 5, 6, 7].map((n) => `Placer${n}`)];
const place = (i) => [8 + (i % 4) * 32, -60, 8 + Math.floor(i / 4) * 32];
export const options = { players: PLAYERS, stand: Object.fromEntries(PLAYERS.map((name, i) => [name, [place(i)[0] + 0.5, -60, place(i)[2] + 0.5]])), settle: 60, time: 'midnight',
  rules: ['mobgriefing false', 'naturalregeneration true'] };
export const HALF = 620;
const RING = [[-4, -4], [0, -4], [4, -4], [-4, 0], [4, 0], [-4, 4], [0, 4], [4, 4]];
const ROUND = 2 * HALF + 20;
const rounds = Math.ceil(shared.mobs.length / 64);
export const scenarios = Object.fromEntries(PLAYERS.map((player, i) => [`looks ${i}`, {
  origin: place(i),
  ticks: rounds * ROUND + 2,
  build(c) {
    c.fill([-6, 0, -6], [6, 4, 6], 'glass');
    for (const [x, z] of [[0, 0], ...RING]) c.fill([x - 1, 0, z - 1], [x + 1, 3, z + 1], 'air');
    c.run(`gamemode creative ${player}`, false);
    c.run(`tp ${player} ${c.at([0, 0, 0]).x + 0.5} ${c.origin.y} ${c.at([0, 0, 0]).z + 0.5} 0 0`, false);
  },
  each(c, t) {
    const k = t % ROUND;
    const round = Math.floor(t / ROUND);
    if (round >= rounds) return;
    if (k === 0) {
      c.run(`gamemode creative ${player}`, false);
      c.mobs = RING.map(([x, z], n) => {
        const kind = shared.mobs[round * 64 + n * 8 + i];
        if (!kind) return undefined;
        const one = grown(c, kind, { x: x + 0.5, y: 0, z: z + 0.5 });
        one.removeEffect('slowness');
        c.note('mob', [kind, round, n]);
        return one;
      });
    }
    if (k === 20) c.mark(`seen ${round}`);
    if (k === HALF) (c.mark(`end ${round}`), c.run(`gamemode spectator ${player}`, false));
    if (k === HALF + 10) c.mark(`alone ${round}`);
    if (k === 2 * HALF + 10) (c.mark(`end ${round}`), c.mobs.forEach((one) => one?.isValid && one.remove()));
  },
}]));
