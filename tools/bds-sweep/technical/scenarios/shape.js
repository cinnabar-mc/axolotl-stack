// L2: the chunks that tick around a player, as rows of `dz: first dx .. last dx`, from the middle and the
// corner of its chunk. Scripts and commands reach only chunks that tick (`distance`).
export const options = { players: ['BDSSweep'], stand: [[8, -60, 8]], settle: 100 };
const look = (c) => {
  const rows = {};
  for (let z = -16; z <= 16; z++) {
    const seen = [];
    for (let x = -16; x <= 16; x++) if (c.block([x * 16, 0, z * 16])) seen.push(x);
    if (seen.length) rows[z] = `${seen[0]}..${seen.at(-1)}${seen.length === seen.at(-1) - seen[0] + 1 ? '' : ' with holes'}`;
  }
  c.note('ticking', rows);
};
export const scenarios = {
  shape: {
    origin: [0, -60, 0],
    ticks: 130,
    at: { 0: look, 5: (c) => c.run('tp BDSSweep 15.9 -60 15.9'), 60: look, 65: (c) => c.run('tp BDSSweep 24 -60 8'), 125: look },
  },
};
