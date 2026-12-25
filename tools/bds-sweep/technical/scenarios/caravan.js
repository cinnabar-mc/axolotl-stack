// Llamas: twelve loose ones and one led by a player that walks: who joins, in which order and how far apart.
const P = 'BDSSweep';
export const options = { players: [P], stand: [[8.5, -60, 8.5, -90, 0]], settle: 40, first: [8, 8] };
export const scenarios = {
  caravan: {
    ticks: 700,
    build(c) {
      for (let i = 0; i < 12; i++) c.summon('llama', [-3 - 2 * (i % 4), 0, -3 + 3 * Math.floor(i / 4)], '0 0 minecraft:spawn_adult');
    },
    at: {
      0(c) {
        c.all = c.dimension.getEntities({ type: 'minecraft:llama' });
        c.note('llamas', c.all.length);
        c.all[0].getComponent('minecraft:leashable').leashTo(c.player(P));
      },
      100: (c) => c.order(P, 'move 1 0'),
      500: (c) => c.order(P, 'move 0 0'),
      600: (c) => c.all[0].getComponent('minecraft:leashable').unleash(),
    },
    each(c, t) {
      if (t % 20) return;
      const at = (e) => [e.location.x - c.origin.x, e.location.z - c.origin.z].map((n) => Math.round(n * 100) / 100);
      c.note('player', at(c.player(P)));
      c.note('llamas', c.all.map((e) => (e.isValid ? at(e) : null)));
    },
  },
};
