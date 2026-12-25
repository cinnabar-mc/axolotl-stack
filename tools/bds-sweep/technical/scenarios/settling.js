// world.liquids: what the liquids of a new piece of terrain do from the tick it is first there. A creative player is put at a
// place nobody has seen; every cell of water and lava between two heights is read every tick, and what changes is kept.
import { BlockVolume, system } from '@minecraft/server';
import { shared } from './shared.js';

const P = 'BDSSweep';
export const options = { players: [P], stand: [[0.5, 200, 0.5]], settle: 100, time: 'noon', areas: [], rules: ['randomtickspeed 0'] };
const R = 24;
const LIQUIDS = { includeTypes: ['minecraft:water', 'minecraft:flowing_water', 'minecraft:lava', 'minecraft:flowing_lava'] };
const key = (at) => `${at.x} ${at.y} ${at.z}`;
// Sources that could flow: air beside or under them, inside their chunk.
const open = (c, now) => [...now].filter(([, text]) => text.endsWith(' 0')).map(([at]) => at).filter((at) => {
  const [x, y, z] = at.split(' ').map(Number);
  return [[1, 0, 0], [-1, 0, 0], [0, 0, 1], [0, 0, -1], [0, -1, 0]].some(([dx, dy, dz]) => {
    if (Math.floor((x + dx) / 16) !== Math.floor(x / 16) || Math.floor((z + dz) / 16) !== Math.floor(z / 16) || y + dy < shared.low) return false;
    return c.dimension.getBlock({ x: x + dx, y: y + dy, z: z + dz })?.isAir;
  });
});
export const scenarios = {
  settling: {
    unloaded: true,
    ticks: shared.places.length * 420,
    build: (c) => c.run(`gamemode creative ${P}`),
    each(c, t) {
      const n = Math.floor(t / 420);
      const k = t % 420;
      const [x, z] = shared.places[n];
      if (k === 0) {
        c.run(`tp ${P} ${x + 0.5} 200 ${z + 0.5}`);
        Object.assign(c, { chunks: {}, seen: new Map(), out: [], from: system.currentTick });
      }
      // Each chunk by itself, from the tick it is there.
      for (let cx = Math.floor((x - R) / 16); cx <= Math.floor((x + R) / 16); cx++) for (let cz = Math.floor((z - R) / 16); cz <= Math.floor((z + R) / 16); cz++) {
        const name = `${cx} ${cz}`;
        const there = c.chunks[name];
        if (there && k - there.since > 200) continue;
        let list;
        try {
          if (!c.dimension.getBlock({ x: cx * 16, y: 0, z: cz * 16 })) continue;
          list = c.dimension.getBlocks(new BlockVolume({ x: cx * 16, y: shared.low, z: cz * 16 }, { x: cx * 16 + 15, y: shared.high, z: cz * 16 + 15 }), LIQUIDS);
        } catch (error) {
          continue;
        }
        const now = new Map();
        for (const at of list.getBlockLocationIterator()) {
          const block = c.dimension.getBlock(at);
          const states = block.permutation.getAllStates();
          now.set(key(at), `${block.typeId.slice(10)} ${states.liquid_depth}`);
        }
        if (!there) {
          c.chunks[name] = { since: k, was: now, first: now.size, flowing: [...now.values()].filter((text) => !text.endsWith(' 0')).length, open: open(c, now), changes: [] };
          continue;
        }
        for (const [at, text] of now) if (there.was.get(at) !== text) there.changes.push([k - there.since, at, there.was.get(at) ?? '-', text]);
        for (const [at, text] of there.was) if (!now.has(at)) there.changes.push([k - there.since, at, text, '-']);
        there.was = now;
      }
      if (k === 419) for (const [name, { since, first, flowing, open: at, changes, was }] of Object.entries(c.chunks)) {
        const still = new Set(open(c, was));
        c.note(`${x} ${z} | ${name}`, { since, first, flowing, open: at.length, stay: at.filter((one) => still.has(one)), changes });
      }
    },
  },
};
