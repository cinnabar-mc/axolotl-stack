// What the `trials_*` groups share: four survival players far apart, each with an arena and a mob of its own.
export const PLAYERS = ['BDSSweep', 'Placer1', 'Placer2', 'Placer3'];
export const SPOTS = PLAYERS.map((_, i) => [40 + 160 * i, 40]);
export const RULES = ['mobgriefing true', 'dodaylightcycle false', 'dofiretick false', 'naturalregeneration false'];
export const options = {
  players: PLAYERS, stand: SPOTS.map(([x, z]) => [x + 0.5, -60, z + 0.5, 0, 0]), settle: 60, time: 'midnight', areas: [], rules: RULES,
};
export const r = (n, by = 1e4) => Math.round(n * by) / by;
export const vec = ({ x, y, z }, o = { x: 0, y: 0, z: 0 }) => [r(x - o.x), r(y - o.y), r(z - o.z)];
export const attempt = (f) => {
  try {
    return f();
  } catch (error) {
    return undefined;
  }
};
export const others = (c, far = 60) => c.dimension.getEntities({ location: c.at([0, 0, 0]), maxDistance: far, excludeTypes: ['minecraft:player'] });
export const sweep = (c, far) => others(c, far).forEach((e) => e.remove());
// A survival player nothing kills, standing still on a spot of the cell.
export const stand = (c, name, [x, y, z] = [0.5, 0, 0.5], mode = 'survival') => {
  c.run(`gamemode ${mode} ${name}`, false);
  c.run(`effect ${name} clear`, false);
  c.run(`effect ${name} health_boost infinite 200 true`, false);
  c.run(`effect ${name} instant_health 1 20 true`, false);
  place(c, name, [x, y, z]);
};
export const place = (c, name, [x, y, z], yaw = 0, pitch = 0) =>
  c.run(`tp ${name} ${c.origin.x + x} ${c.origin.y + y} ${c.origin.z + z} ${yaw} ${pitch}`, false);
export const hold = (one) => attempt(() => one.addEffect('slowness', 20000, { amplifier: 255, showParticles: false }));
// An actor at a place of the cell: what scripts may not make comes out of a structure (`extras().actors`).
export const make = (c, kind, [x, y, z]) => {
  const at = { x: c.origin.x + x, y: c.origin.y + y, z: c.origin.z + z };
  const plain = attempt(() => c.dimension.spawnEntity(`minecraft:${kind}`, at));
  if (plain) return plain;
  c.run(`structure load tech:${kind} ${Math.floor(at.x)} ${Math.floor(at.y)} ${Math.floor(at.z)}`, false);
  const one = c.dimension.getEntities({ location: at, maxDistance: 2, type: `minecraft:${kind}` })[0];
  one?.teleport(at);
  return one;
};
// A projectile that flies exactly along `v`.
export const launch = (c, kind, at, [x, y, z], owner) => {
  const one = make(c, kind, at);
  const thrown = one?.getComponent('minecraft:projectile');
  if (!thrown) return void c.errors.push(`t=${c.t} no ${kind}`);
  if (owner) thrown.owner = owner;
  thrown.shoot({ x, y, z }, { uncertainty: 0 });
  return one;
};
