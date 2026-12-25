// M8: what hoglins and piglins shun, in the Nether: one at the block, a lane of 20 to flee along; how far off it is every
// ten ticks. The control has stone there. A mob looks 8 blocks far, so no lane has another's block nearer than that.
export const options = { settle: 40, areas: [], rules: ['dofiretick false', 'mobgriefing false'] };
export const scenarios = {};
const START = 300;
const TICKS = 600;
const BLOCKS = {
  stone: ['stone'], 'warped fungus': ['warped_fungus', 'warped_nylium'], 'an empty flower pot': ['flower_pot'], 'crimson fungus': ['crimson_fungus', 'crimson_nylium'],
  portal: ['portal'], 'respawn anchor': ['respawn_anchor'], 'soul fire': ['soul_fire', 'soul_soil'], 'soul torch': ['soul_torch'], 'soul lantern': ['soul_lantern'], 'soul campfire': ['soul_campfire'],
};
let n = 0;
for (const kind of ['hoglin', 'piglin', 'piglin_brute'])
  for (const [name, [block, below]] of Object.entries(BLOCKS)) {
      const lane = n++;
      scenarios[`${kind}, ${name}`] = {
        dimension: 'nether',
        unloaded: true,
        origin: [4 + 28 * (lane % 4), 100, 4 + 20 * Math.floor(lane / 4)],
        ticks: START + TICKS,
        each(c, tick) {
          const t = tick - START;
          if (t === -20) {
            c.fill([-1, -1, -2], [21, 4, 2], 'glass').fill([0, -1, -1], [20, -1, 1], 'netherrack').fill([0, 0, -1], [20, 3, 1], 'air');
            if (below) c.set([1, -1, 0], below);
            c.run(`setblock ${c.text([1, 0, 0])} ${block}`, false);
            c.note('stands there', c.describe([1, 0, 0]).split('[')[0]);
          }
          if (t === 0)
            for (let i = 0; i < 200; i++) {
              c.one = c.dimension.spawnEntity(`minecraft:${kind}`, c.at([3.5, 0, 0.5]));
              if (!c.one.hasComponent('minecraft:is_baby')) break;
              c.one.remove();
            }
          if (t > 0 && t % 10 === 0) c.note('at', c.one.isValid ? Math.round((c.one.location.x - c.origin.x - 1.5) * 10) / 10 : null);
          if (t === TICKS - 1 && c.one.isValid) c.one.remove();
        },
      };
    }
