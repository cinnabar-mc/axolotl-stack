// L2: what goes on in the chunks around a player, by distance. The player stands in chunk (0, 0).
import { chunk } from './kinds.js';

export const options = { players: ['BDSSweep'], stand: [[3.5, -60, 3.5]], settle: 60, y: -64,
  rules: ['randomtickspeed 200'] };
export const scenarios = {};
// Straight east, and along the diagonal.
for (let d = 0; d <= 6; d++) scenarios[`east${d}`] = chunk([d * 16, -64, 0]);
for (let d = 1; d <= 4; d++) scenarios[`diagonal${d}`] = chunk([d * 16, -64, d * 16]);
