// An iron sword in a player's hand: a creative player, whom a shulker does not shoot at (so it is shut most of the time), and a survival player in a bay, for whom it is open.
import { EYE, RULES, clean, hurts, r, shulker, tick, vec } from './shulkers.js';
import { give } from './clicks.js';
export const options = { players: [EYE, 'Placer1'], stand: [[0.5, -60, 0.5, -90, 0], [40.5, -60, 0.5, -90, 0]], settle: 40, time: 'midnight', areas: [[-80, -64, 79, 63]], rules: RULES };
const ROUND = 20;
export const scenarios = Object.fromEntries([[EYE, 'creative', 0], ['Placer1', 'survival', 40]].map(([player, mode, x]) => [mode, {
  origin: [x, -60, 0], ticks: 1000,
  build(c) {
    if (x === 0) clean(c);
    c.run(`gamemode ${mode} ${player}`, false);
    c.fill([-1, 0, -1], [0, 2, 1], 'glass').fill([0, 0, 0], [0, 1, 0], 'air');
    c.run(`tp ${player} ${x + 0.5} -60 0.5 -90 0`, false);
    c.run(`effect ${player} resistance infinite 255 true`, false);
  },
  each(c, t) {
    if (x === 0) tick(c, t);
    const k = t % ROUND;
    if (t === 2) { give(c, player, 'minecraft:iron_sword', 1); c.order(player, 'select 0'); }
    if (k === 0 && (!c.one?.isValid || vec(c.one.location, c.home).some((n) => Math.abs(n) > 0.2))) {
      if (c.one?.isValid) { c.note('went', vec(c.one.location, c.home)); c.one.remove(); }
      c.one = shulker(c, [2, 0, 0]); c.home = c.one.location; c.note('is', c.one.id);
    }
    if (k === 1) c.one.getComponent('minecraft:health').setCurrentValue(30);
    if (k === 5 && t > 40) c.order(player, `attack-named ${c.one.id}`);
    if (c.one?.isValid) {
      const now = c.one.getComponent('minecraft:health').currentValue;
      if (c.was !== undefined && now < c.was) c.note('blow', [c.one.id, r(c.was - now)]);
      c.was = now;
    }
  },
}]));
