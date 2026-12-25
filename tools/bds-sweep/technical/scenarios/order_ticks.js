// L1: scheduled ticks against block actors and against what the circuit decided, all of one chunk and one
// tick. Still water woken at tick w looks around in tick w + 4; sand set at tick w in tick w + 1. The cell
// beside (below) it is cleared in a known tick, by a piston that starts to pull (block actor) or by TNT a
// circuit lights. Woken for that very tick, it goes at once only when it comes second.
export const options = { spacing: 16, columns: 8, settle: 30 };
export const scenarios = {};
const INPUT = 10;

const basin = (c) => {
  c.fill([-1, -1, -1], [5, 1, 1], 'glass');
  c.set([1, 0, 0], 'stone');
  c.set([0, 0, 0], 'water');
};
const both = (...events) => {
  const at = {};
  for (const [t, act] of events) {
    const before = at[t];
    at[t] = before ? (c) => (before(c), act(c)) : act;
  }
  return at;
};

for (const phase of [0, 1]) {
  const input = INPUT + phase;
  for (let wake = 4; wake < 13; wake++) {
    const waker = [wake, (c) => c.set([0, 1, 0], 'stone')];
    const common = { ticks: 30, states: ['liquid_depth'] };
    scenarios[`water_piston_input${input}_wake${wake}`] = {
      ...common,
      build(c) {
        basin(c);
        c.set([3, 0, 0], 'sticky_piston', { facing_direction: 5 });
        c.set([2, 0, 0], 'air');
        c.set([4, 0, 0], 'redstone_block');
      },
      at: both([input, (c) => c.set([4, 0, 0], 'glass')], waker),
      blocks: { cell: [1, 0, 0], arm: [2, 0, 0] },
    };
    scenarios[`water_tnt_input${input}_wake${wake}`] = {
      ...common,
      build(c) {
        basin(c);
        c.set([1, 0, 0], 'tnt');
      },
      at: both([input, (c) => c.set([1, 1, 0], 'redstone_block')], waker),
      blocks: { cell: [1, 0, 0] },
    };
  }
}
