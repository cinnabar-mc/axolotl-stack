// A wandering trader that leaves (M13): sent as the world sends one, with its two llamas; at 200 it is told that its time is up. The player stands 30 or 60
// blocks away. In `tamed` scenes the first llama is tamed on its lead and carries 10 stone in a chest, in `let go` ones it is taken off the lead.
export const options = { players: ['BDSSweep'], stand: [[8.5, -60, 8.5]], settle: 5, areas: [], rules: ['dodaylightcycle false'] };
export const scenarios = {};
const cases = [['tamed, 30 blocks away', 30, 0], ['as they came, 30 blocks away', -30, 0], ['let go, 30 blocks away', 0, 30], ['tamed, 60 blocks away', 0, -60], ['as they came, 20 blocks away', 14, 14]];
const mobs = (c) => c.entities([[-7, -1, -7], [7, 6, 7]]);
const holder = (one) => {
  const lead = one.getComponent('minecraft:leashable');
  return lead?.isLeashed ? lead.leashHolder?.typeId?.slice(10) ?? 'something' : 'nobody';
};
for (const [name, x, z] of cases) {
  scenarios[name] = {
    origin: [8 + x, -60, 8 + z],
    ticks: 1800,
    build: (c) => (c.fill([-6, 0, -6], [6, 3, 6], 'barrier').fill([-5, 0, -5], [5, 3, 5], 'air'), c.summon('wandering_trader', [0, 0, 0], '0 0 minecraft:scheduled')),
    at: {
      40(c) {
        const [first, second] = mobs(c).filter((e) => e.typeId === 'minecraft:trader_llama');
        if (!second) return c.note('llamas', 'not two');
        c.first = first.id;
        if (name.startsWith('tamed')) {
          const mount = first.getComponent('minecraft:tamemount');
          c.note('tamed', mount ? mount.tameToPlayer(true, c.player('BDSSweep')) ?? true : 'cannot');
        }
        if (name.startsWith('let go')) first.getComponent('minecraft:leashable').unleash();
      },
      60(c) {
        const first = mobs(c).find((e) => e.id === c.first);
        if (!name.startsWith('tamed') || !first) return;
        first.triggerEvent('minecraft:on_chest');
      },
      80(c) {
        const first = mobs(c).find((e) => e.id === c.first);
        if (!name.startsWith('tamed') || !first) return;
        const box = first.getComponent('minecraft:inventory')?.container;
        c.note('slots', box?.size ?? 0);
        try {
          box.setItem(box.size - 1, c.item('stone', 10));
        } catch (error) {
          c.note('no room', `${error}`);
        }
      },
      200: (c) => mobs(c).filter((e) => e.typeId === 'minecraft:wandering_trader').forEach((e) => e.triggerEvent('minecraft:start_despawn')),
      // Those that were too near for it: the player walks off.
      1200: (c) => name.endsWith('20 blocks away') && c.run('tp BDSSweep 8.5 -60 -1.5'),
    },
    each(c) {
      const seen = new Set();
      for (const one of mobs(c)) {
        const kind = one.typeId.slice(10);
        if (kind === 'player') continue;
        const key = `${kind}${one.id === c.first ? ', the first' : ''} ${c.number(one.id)}`;
        seen.add(key);
        if (kind === 'item') c.change(key, c.stackOf(one));
        else c.change(key, ['held by', holder(one), one.getComponent('minecraft:is_tamed') ? 'tame' : 'wild', one.getComponent('minecraft:is_chested') ? 'chest' : 'no chest', Math.round(one.getComponent('minecraft:health')?.currentValue ?? 0)]);
      }
      for (const key of c.there ?? []) if (!seen.has(key)) c.change(key, 'gone');
      c.there = [...new Set([...(c.there ?? []), ...seen])];
    },
  };
}
