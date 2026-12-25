// TNT that gets power and is broken in nearly the same tick: a block of redstone or a lever turned on beside it by script, and a client,
// one in survival and one in creative, that starts to break it so many ticks before or after. Per try: when the block went, whether lit TNT and
// whether an item came. The offset asked for is not the one that came about (the client is told by chat): each try notes both.
export const options = {
  players: ['Survivor', 'Creator'], stand: [[8.5, -60, 6.5, 0, 30], [40.5, -60, 6.5, 0, 30]], settle: 40, areas: [],
  rules: ['tntexplodes true', 'dotiledrops true', 'mobgriefing false'],
};
const WAYS = ['redstone_block', 'lever'];
// `undefined`: nobody breaks it, to see when it lights by itself.
const OFFSETS = [undefined, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12];
const TRIES = 6;
const EACH = 44;
export const scenarios = {};
for (const [who, x] of [['Survivor', 8], ['Creator', 40]]) {
  const plan = [];
  for (let n = 0; n < TRIES; n++) for (const by of WAYS) for (const offset of OFFSETS) plan.push([by, offset]);
  scenarios[who] = {
    origin: [x, -60, 8],
    ticks: plan.length * EACH + 5,
    build: (c) => c.run(`gamemode ${who === 'Creator' ? 'creative' : 'survival'} ${who}`),
    each(c, t) {
      const [by, offset] = plan[Math.floor(t / EACH)] ?? [];
      if (!by) return;
      const at = t % EACH;
      const near = () => c.entities([[-3, -1, -3], [3, 4, 3]]);
      if (at === 0) {
        c.run(`tp ${who} ${c.text([0, 0, 0]).split(' ')[0]}.5 -60 6.5 0 30`, false);
        c.set([1, 0, 0], 'air').set([0, 0, 0], 'tnt');
        if (by === 'lever') c.set([1, 0, 0], 'lever', { lever_direction: 'up_north_south', open_bit: false });
        c.try = { power: undefined, gone: undefined, lit: undefined, item: undefined };
      }
      // The power comes at 12; the order goes out `offset` ticks before that, less what a chat line takes.
      if (offset !== undefined && at === 12 - 6 + offset) c.order(who, `mine ${c.text([0, 0, 0])} 2 1`);
      const seen = near();
      const tnt = seen.some((e) => e.typeId === 'minecraft:tnt');
      const item = seen.some((e) => e.typeId === 'minecraft:item' && c.stackOf(e).startsWith('tnt'));
      if (at > 0) {
        if (c.try.gone === undefined && !c.describe([0, 0, 0]).startsWith('tnt')) c.try.gone = at - 12;
        if (c.try.lit === undefined && tnt) c.try.lit = at - 12;
        if (c.try.item === undefined && item) c.try.item = at - 12;
      }
      if (at === 12) by === 'lever' ? c.set([1, 0, 0], 'lever', { lever_direction: 'up_north_south', open_bit: true }) : c.set([1, 0, 0], 'redstone_block');
      // The key is up: BDS has to be told, or it goes on with whatever stands there next.
      if (at === EACH - 14) c.order(who, `action abort ${c.text([0, 0, 0])} 2`);
      if (at === EACH - 12) c.order(who, `action stop ${c.text([0, 0, 0])} 2`);
      // And it is taken away long before it goes off.
      if (at === EACH - 6) {
        c.note('try', [by, offset ?? 'nobody', c.try.gone ?? null, c.try.lit ?? null, c.try.item ?? null]);
        near().forEach((e) => e.typeId !== 'minecraft:player' && e.remove());
        c.set([1, 0, 0], 'air').set([0, 0, 0], 'air');
      }
    },
  };
}
