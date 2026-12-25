// For the register of glitches: a player who walks a hundred inputs and lies about them: every place 0.01 short of where
// the inputs lead, a speed (`pos_delta`) of four blocks forward, both, neither, the lag growing by 0.01 an input, and the
// speed claimed while standing. Where BDS has it and how fast, tick by tick; technical_wire.py claims adds what it was
// corrected to and what a second player was sent.
const P = 'BDSSweep';
const W = 'BDSWatch';
export const options = { players: [P, W], stand: [[8.5, -60, 8.5, 0, 0], [16.5, -60, 18.5, 90, 0]], settle: 60, first: [8, 8] };
export const scenarios = {};
const LENGTH = 190;
const round = (n) => Math.round(n * 1e4) / 1e4;
const TRIALS = [
  ['honest', true, [], false],
  ['0.01 short', true, ['offset 0 0 -10'], false],
  ['four blocks claimed', true, [], true],
  ['0.01 short, four blocks claimed', true, ['offset 0 0 -10'], true],
  ['0.01 shorter every input, four blocks claimed', true, ['drift 0 0 -10'], true],
  ['standing, four blocks claimed', false, [], true],
];
TRIALS.forEach(([name, walks, lies, claims], i) => {
  scenarios[name] = {
    origin: [8, -60, 8],
    shift: i * LENGTH,
    ticks: LENGTH - 4,
    at: {
      0(c) {
        c.run(`gamemode survival ${P}`, false);
        c.run(`tp ${P} ${c.at([0, 0, 0]).x + 0.5} ${c.origin.y} ${c.origin.z + 0.5} 0 0`);
        c.order(P, 'look 0 0');
      },
      30(c) {
        c.mark(name);
        // Told in one tick, they begin with the same input.
        lies.forEach((lie) => c.order(P, lie));
        if (claims) c.order(P, 'claim-speed 0 0 4000');
        if (walks) c.order(P, 'move 1 0');
      },
      130(c) {
        c.order(P, 'move 0 0');
        c.order(P, 'offset 0 0 0');
        c.order(P, 'claim-speed off');
        c.note('event', 'honest again');
      },
    },
    each(c, t) {
      if (t < 28) return;
      const who = c.player(P);
      const v = who.getVelocity();
      c.change('at', [who.location.x - c.origin.x, who.location.y - c.origin.y, who.location.z - c.origin.z].map(round));
      c.change('speed', [v.x, v.y, v.z].map(round));
    },
  };
});
