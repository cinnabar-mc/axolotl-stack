// What the village groups share: beds, stairs and villagers without a trade yet.
export const bed = (c, [x, y, z]) => {
  // The head first: a lone foot breaks, a lone head stays until its neighbour changes.
  const half = (head) => ({ direction: 3, head_piece_bit: head, occupied_bit: false });
  c.set([x + 1, y, z], 'bed', half(true));
  c.set([x, y, z], 'bed', half(false));
  c.set([x + 1, y, z], 'bed', half(true));
};
// A stair from the floor at x = 1 up to `h` at x = h, and a floor behind it.
export const stair = (c, h) => {
  for (let i = 1; i <= h; i++) c.fill([i, 0, -1], [i, i - 1, 1], 'stone');
  c.fill([h + 1, 0, -2], [h + 6, h - 1, 3], 'stone');
};
export const villager = (c, offset) => c.summon('villager', offset, '0 0 minecraft:spawn_from_village');
export const villagers = (c, box = [[-60, 0, -40], [60, 14, 40]]) => c.entities(box).filter((e) => e.typeId === 'minecraft:villager_v2');
// Profession (0 none, 4 fletcher), and every 50 ticks the place, of each villager in `c.all`.
export const report = (c, t) =>
  (c.all ?? []).forEach((e, n) => {
    if (!e.isValid) return c.change(`villager ${n}`, 'gone');
    c.change(`profession ${n}`, e.getComponent('minecraft:variant')?.value ?? 0);
    if (t % 50) return;
    const { x, y, z } = e.location;
    c.change(`at ${n}`, [x - c.origin.x, y - c.origin.y, z - c.origin.z].map((v) => Math.round(v * 10) / 10));
  });
