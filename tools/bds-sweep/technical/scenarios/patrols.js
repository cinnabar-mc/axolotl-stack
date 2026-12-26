// Backlog B5: patrol captains with their followers walking over open ground on BDS 1.26.71, and calm captains that lose theirs.
export const options = { players: ['BDSSweep'], stand: [[8.5, -60, 8.5]], settle: 20, areas: [[-80, -80, 95, 95]], time: 'midnight', rules: ['naturalregeneration false'] };
export const scenarios = {};
const round = (n) => Math.round(n * 1e2) / 1e2;
const patrol = (name, x, z, spots, captain = [0.5, 0, 0.5], kind = 'pillager') => {
  scenarios[name] = {
    origin: [x, -60, z],
    ticks: 1500,
    at: {
      2(c) {
        c.who = {};
        if (captain) c.who.captain = c.dimension.spawnEntity('minecraft:pillager', c.at(captain));
        c.who.captain?.triggerEvent('minecraft:promote_to_patrol_captain');
        spots.forEach((at, i) => (c.who[`follower ${i}`] = c.dimension.spawnEntity(`minecraft:${kind}`, c.at(at), { spawnEvent: 'minecraft:spawn_as_patrol_follower' })));
      },
    },
    each(c, t) {
      if (t < 3 || t % 5) return;
      for (const [label, one] of Object.entries(c.who)) c.change(label, one.isValid ? [one.location.x - x, one.location.y + 60, one.location.z - z].map(round) : 'gone');
    },
  };
};
patrol('a patrol', 8, 40, [[2.5, 0, 0.5], [-1.5, 0, 0.5], [0.5, 0, 9.5]]);
patrol('a second patrol', -40, -40, [[2.5, 0, 0.5], [-3.5, 0, 0.5]]);
patrol('a third patrol', 56, -40, [[12.5, 0, 0.5]]);
patrol('a captain alone', -40, 40, []);
patrol('vindicators that follow', 60, 50, [[3.5, 0, 0.5], [-9.5, 0, 0.5]], [0.5, 0, 0.5], 'vindicator');
