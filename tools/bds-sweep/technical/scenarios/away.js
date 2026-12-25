// L2, L3: a place (site.js) whose player leaves, to where its chunks no longer tick but are still sent, to
// where they are unloaded, and nowhere (the control); 200 ticks later the player is back.
import * as site from './site.js';

const ARRIVE = 5;
const BUILD = 60;
const LEAVE = 130;
const RETURN = LEAVE + 200;
const LENGTH = RETURN + 130;
export const options = { players: ['BDSSweep'], stand: [[-200, -60, -200]], settle: 5 };
export const scenarios = {};
[['stays', 0], ['at_9_chunks', 144], ['at_60_chunks', 960]].forEach(([name, dx], i) => {
  const origin = [32, -60, 2000 * i];
  const home = `${origin[0] + 16} -60 ${origin[2] - 3}`;
  scenarios[name] = {
    origin,
    unloaded: true,
    shift: i * LENGTH,
    ticks: LENGTH,
    build() {},
    at: {
      [ARRIVE]: (c) => c.run(`tp BDSSweep ${home}`),
      [BUILD]: site.build,
      ...site.plan(LEAVE),
      [LEAVE]: (c) => dx && c.run(`tp BDSSweep ${origin[0] + 16 + dx} -60 ${origin[2] - 3}`),
      [RETURN]: (c) => dx && c.run(`tp BDSSweep ${home}`),
    },
    watch: BUILD + 2,
    blocks: site.blocks,
    containers: site.containers,
    entities: site.entities,
    states: ['lit', 'minecraft:facing_direction', 'powered_bit', 'liquid_depth', 'extended'],
  };
});
