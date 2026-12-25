// V4: falls of 5, 10 and 20 blocks in a boat and in a minecart, by a pig, a husk and the survival player, against
// the same fall without: the health lost, whether the vehicle survives, what it leaves.
const P = 'BDSSweep';
export const options = { players: [P], stand: [[8.5, -60, 2.5]], settle: 40, first: [8, 8], spacing: 8, columns: 6, time: 'midnight', rules: ['naturalregeneration false'] };
export const scenarios = {};
const fall = (vehicle, rider, h, shift = 0) => {
  scenarios[`${rider} in ${vehicle ?? 'nothing'} from ${h}`] = {
    shift,
    ticks: 110,
    at: {
      0(c) {
        const top = [0, h, 0];
        c.fill([-1, h - 1, -1], [1, h - 1, 1], 'stone');
        // A minecart falls through a floor laid in its tick; a rail holds it.
        if (vehicle === 'minecart') c.set(top, 'rail');
        if (vehicle) c.vehicle = c.dimension.spawnEntity(`minecraft:${vehicle}`, { x: c.at(top).x + 0.5, y: c.at(top).y, z: c.at(top).z + 0.5 });
        if (rider === 'player') {
          c.run(`gamemode survival ${P}`);
          c.run(`effect ${P} instant_health 1 10`, false);
          c.run(`tp ${P} ${c.at(top).x + 0.5} ${c.at(top).y} ${c.at(top).z + 0.5}`);
          c.who = c.player(P);
          // Reports far off are not taken: the boat falls as BDS lets it.
          c.order(P, 'ride server 3000 3000 3000');
        } else c.who = c.dimension.spawnEntity(`minecraft:${rider}`, { x: c.at(top).x + 0.5, y: c.at(top).y, z: c.at(top).z + 0.5 });
        // Far from the player a monster would be gone at once.
        if (rider !== 'player') c.who.nameTag = 'Rider';
      },
      15: (c) => vehicle && c.note('sits', c.vehicle.getComponent('minecraft:rideable').addRider(c.who)),
      30: (c) => c.fill([-1, h - 1, -1], [1, h - 1, 1], 'air'),
      100(c) {
        c.note('left', c.entities([[-3, 0, -3], [3, 3, 3]]).map((e) => `${e.typeId.slice(10)} ${c.stackOf(e)}`.trim()).sort());
        if (rider === 'player') c.vehicle?.isValid && c.vehicle.getComponent('minecraft:rideable').ejectRiders();
        else if (c.who?.isValid) c.who.remove();
      },
    },
    each(c, t) {
      if (t < 2 || (t > 99 && rider !== 'player')) return;
      c.change('health', c.who?.isValid ? c.who.getComponent('minecraft:health').currentValue : 'dead');
      c.change('vehicle', vehicle ? c.vehicle.isValid : null);
      if (c.who?.isValid && t < 98) c.change('height', Math.round((c.who.location.y - c.origin.y) * 1e3) / 1e3);
    },
  };
};
for (const vehicle of ['boat', 'minecart', undefined]) for (const rider of ['husk', 'pig']) for (const h of [5, 10, 20]) fall(vehicle, rider, h);
let shift = 112;
for (const vehicle of ['boat', 'minecart', undefined]) for (const h of [5, 10, 20]) (fall(vehicle, 'player', h, shift), (shift += 112));
