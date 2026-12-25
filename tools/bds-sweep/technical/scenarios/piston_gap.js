// A piston that moves an actor against something solid (M16). The piston at [0, 0, 0] has one free cell before its head (or two), and behind it a block, a slab or a fence.
// In the cell: a cow, a chicken, a cow and an item, an item. Powered at 40, the power goes at 70. East, north, up and down; also with slime, with a honey block and
// with a plain block that is pushed into the cell.
export const options = { spacing: 12, columns: 12, y: -40, first: [24, 24], settle: 40 };
export const scenarios = {};
// Sideways the state names the side the piston's back is on.
const WAYS = { east: [1, 0, 0, 4], north: [0, 0, -1, 3], up: [0, 1, 0, 1], down: [0, -1, 0, 0] };
const round = (n) => Math.round(n * 1000) / 1000;
const COMPANY = { cow: ['cow'], chicken: ['chicken'], 'cow and item': ['cow', 'item'], item: ['item'], villager: ['villager_v2'] };
const step = ([x, y, z], [dx, dy, dz], n) => [x + dx * n, y + dy * n, z + dz * n];
const scene = (way, who, stop, { gap = 1, front } = {}) => {
  const [dx, dy, dz, facing] = WAYS[way];
  const dir = [dx, dy, dz];
  const power = step([0, 0, 0], dir, -1);
  const first = front ? 2 : 1;
  const cell = step([0, 0, 0], dir, first);
  scenarios[`${way}, ${who}, ${stop ?? 'nothing'} ${gap} behind${front ? `, ${front} on the head` : ''}`] = {
    ticks: 130,
    build(c) {
      // A shaft of obsidian, which slime cannot take along, so that nothing leaves the row: open where the piston, the cell and what is behind it are.
      c.fill([-5, -5, -5], [5, 5, 5], 'air');
      const ends = [step([0, 0, 0], dir, -2), step([0, 0, 0], dir, first + gap + 2)];
      const low = [0, 1, 2].map((i) => Math.min(ends[0][i], ends[1][i]) - (dir[i] ? 0 : 1));
      const high = [0, 1, 2].map((i) => Math.max(ends[0][i], ends[1][i]) + (dir[i] ? 0 : 1) + (i === 1 && !dy ? 1 : 0));
      c.fill(low, high, 'obsidian');
      for (let n = 1; n < first + gap; n++) {
        const at = step([0, 0, 0], dir, n);
        c.set(at, 'air');
        if (!dy) c.set([at[0], 1, at[2]], 'air');
      }
      c.set([0, 0, 0], 'piston', { facing_direction: facing });
      if (front) c.set(step([0, 0, 0], dir, 1), front);
      if (stop) c.set(step([0, 0, 0], dir, first + gap), stop);
      else c.set(step([0, 0, 0], dir, first + gap), 'air');
    },
    at: {
      0(c) {
        const [x, y, z] = way === 'up' ? cell : way === 'down' ? step(cell, dir, gap - 1) : cell;
        for (const kind of COMPANY[who]) {
          if (kind === 'item') c.drop([x, y, z], 'stone', 1);
          else c.summon(kind === 'villager_v2' ? 'villager' : kind, [x, y, z], kind === 'villager_v2' ? '' : `0 0 minecraft:${kind === 'cow' ? 'ageable_grow_up' : 'spawn_adult'}`);
        }
      },
      2(c) {
        c.all = c.entities([[-5, -5, -5], [5, 6, 5]]);
        for (const e of c.all) if (e.typeId !== 'minecraft:item') e.addEffect('slowness', 20000, { amplifier: 254, showParticles: false });
      },
      40: (c) => c.set(power, 'redstone_block'),
      70: (c) => c.set(power, 'air'),
    },
    each(c, t) {
      if (t < 30) return;
      for (const e of c.all ?? []) {
        const name = `${e.isValid ? e.typeId.slice(10) : 'gone'} ${c.all.indexOf(e)}`;
        if (!e.isValid) { c.change(`actor ${c.all.indexOf(e)}`, 'gone'); continue; }
        const v = e.getVelocity();
        c.change(name, [round(e.location.x - c.origin.x), round(e.location.y - c.origin.y), round(e.location.z - c.origin.z), round(v.x), round(v.y), round(v.z), e.isOnGround, round(e.getComponent('minecraft:health')?.currentValue ?? 0)]);
      }
      c.change('head', c.describe(step([0, 0, 0], dir, 1)));
      if (front) c.change('pushed', c.describe(cell));
    },
  };
};
for (const way of Object.keys(WAYS)) {
  for (const who of Object.keys(COMPANY)) scene(way, who, 'stone');
  for (const stop of ['smooth_stone_slab', 'oak_fence', undefined]) scene(way, 'cow', stop);
  scene(way, 'cow', 'stone', { gap: 2 });
  for (const front of ['slime', 'honey_block', 'stone']) {
    scene(way, 'cow', 'stone', { front });
    scene(way, 'item', 'stone', { front });
    scene(way, 'cow', 'stone', { front, gap: 2 });
  }
}
