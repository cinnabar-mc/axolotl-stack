// L4: the same place (site.js) with the server stopped in the middle of everything. The runner sends `stop`
// once this session printed tick `options.stop`; the last tick it printed is close to the last one played.
import * as site from './site.js';

// `stop` takes effect some ticks after it was asked for: the site is started for the tick after that.
const STOP = 60;
export const options = { settle: 40, stop: STOP, first: [32, 32], areas: [[16, 16, 79, 79]] };
export const scenarios = {
  site: {
    ticks: 240,
    build: site.build,
    at: site.plan(STOP + 4),
    blocks: site.blocks,
    containers: site.containers,
    entities: site.entities,
    states: ['lit', 'minecraft:facing_direction', 'powered_bit', 'liquid_depth', 'extended'],
  },
};
