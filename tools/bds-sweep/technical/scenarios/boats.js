// V1: a rowed boat on BDS, which moves it by the keys and corrects the client: every surface from rest to full speed
// and to rest again, each key and paddle alone, backwards, turning. The client reports a place 3 blocks off on every
// axis, which BDS never takes, so all of this is BDS's own simulation.
import { RIDER, row, trials } from './boats.js';

export const options = { players: [RIDER, 'BDSWatch'], stand: [[8.5, -58, 8.5], [28.5, -54, 14.5]], settle: 40 };
const off = (c) => c.order(RIDER, 'ride server 3000 3000 3000');
const list = [];
// Keys held from the 5th to the 85th tick, then let go.
const add = (surface, name, press, { ticks = 125, more = {} } = {}) =>
  list.push({ name: `${surface}, ${name}`, surface, ticks, acts: { 0: off, 5: press, 85: (c) => (row(c, 0, 'none'), c.order(RIDER, 'ride yaw 0 0')), ...more } });
for (const surface of ['water', 'land', 'stone', 'ice', 'packed_ice', 'blue_ice']) add(surface, 'forward and both paddles', (c) => row(c, 1, 'both'));
for (const surface of ['water', 'packed_ice']) {
  add(surface, 'forward, no paddle', (c) => row(c, 1, 'none'));
  add(surface, 'back', (c) => row(c, -1, 'none'));
}
for (const surface of ['lake', 'packed_lake']) {
  add(surface, 'key left', (c) => c.order(RIDER, 'move 0 1'));
  add(surface, 'key forward and left', (c) => c.order(RIDER, 'move 1 1'));
  add(surface, 'key back and right', (c) => c.order(RIDER, 'move -1 -1'));
}
add('water', 'both paddles, no key', (c) => row(c, 0, 'both'));
add('water', 'left paddle, no key', (c) => row(c, 0, 'left'));
add('water', 'right paddle, no key', (c) => row(c, 0, 'right'));
// The client turns the boat it reports by 2 degrees an input.
add('water', 'forward, the client turns', (c) => (row(c, 1, 'both'), c.order(RIDER, 'ride yaw 0 2000')));
export const scenarios = trials(list);
