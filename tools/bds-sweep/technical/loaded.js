// Which chunks are loaded at a far place, told from outside. Neither commands nor scripts reach a chunk that does not tick, but
// a script finds an entity by its id as long as its chunk is loaded: an armor stand in every chunk of a square tells.
export const REACH = 9;
const areas = (site) => {
  // At most 100 chunks an area, ten areas at once.
  const out = [];
  for (let low = -REACH; low <= REACH; low += 5) out.push([low, Math.min(REACH, low + 4)]);
  return out.map(([low, high], i) => [`${site.name}${i}`, site.x + low * 16, site.z - REACH * 16, site.x + high * 16 + 15, site.z + REACH * 16 + 15]);
};
// Puts the stands of `sites` ({ name, x, z }: the corner of the middle chunk), two sites at a time; call it every tick until it says true.
// A site may be in another `dimension`, its stands at `y`.
const home = (c, site) => site.dimension ?? c.dimension;
const cell = (site, dx, dz) => ({ x: site.x + dx * 16 + 8, y: site.y ?? -60, z: site.z + dz * 16 + 8 });
export const plant = (c, sites, t) => {
  c.planted ??= { at: 0, since: t };
  const p = c.planted;
  const now = sites.slice(p.at, p.at + 2);
  if (!now.length) return true;
  if (t === p.since) for (const site of now) for (const [name, ...box] of areas(site)) home(c, site).runCommand(`tickingarea add ${box[0]} 0 ${box[1]} ${box[2]} 0 ${box[3]} ${name} true`);
  const spots = [];
  for (const site of now) for (let dx = -REACH; dx <= REACH; dx++) for (let dz = -REACH; dz <= REACH; dz++) spots.push([site, dx, dz]);
  if (!p.done) {
    if (t - p.since < 20 || t % 5 || !spots.every(([site, dx, dz]) => home(c, site).getBlock(cell(site, dx, dz)))) return false;
    for (const [site, dx, dz] of spots) {
      site.stands ??= new Map();
      const stand = home(c, site).spawnEntity('minecraft:armor_stand', cell(site, dx, dz));
      site.stands.set(`${dx} ${dz}`, stand.id);
    }
    p.done = t;
  }
  if (t < p.done + 20) return false;
  if (t === p.done + 20) {
    for (const site of now) for (const [name] of areas(site)) home(c, site).runCommand(`tickingarea remove ${name}`);
    return false;
  }
  if (t < p.done + 40) return false;
  Object.assign(p, { at: p.at + 2, since: t + 1, done: undefined });
  return p.at >= sites.length;
};
// [chunks loaded, their x and z from the middle, whether they fill that box, how many of them a script reaches (those tick)].
export const seen = (c, site, world) => {
  const there = [...site.stands].filter(([, id]) => world.getEntity(id)).map(([at]) => at.split(' ').map(Number));
  if (!there.length) return 0;
  const [xs, zs] = [0, 1].map((axis) => there.map((at) => at[axis]));
  const box = [Math.min(...xs), Math.max(...xs), Math.min(...zs), Math.max(...zs)];
  const reached = there.filter(([dx, dz]) => {
    try {
      return home(c, site).getBlock(cell(site, dx, dz));
    } catch (error) {
      return false;
    }
  }).length;
  return [there.length, box, there.length === (box[1] - box[0] + 1) * (box[3] - box[2] + 1), reached];
};
