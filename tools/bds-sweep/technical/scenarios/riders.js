// How high mobs sit: riders put on mounts with /ride, their feet against the mount's, in blocks. The client's
// capture holds what a viewer is sent (AddActor, SetActorLink, the seat in the rider's actor data).
export const options = { players: ['BDSSweep'], stand: [[30, -60, 30]], spacing: 7, columns: 8, first: [8, 8], settle: 60, time: 'midnight' };
export const scenarios = {};

// Mounts as adults, and the riders each is offered.
const MOUNTS = {
  horse: 'minecraft:spawn_adult', zombie_horse: 'minecraft:spawn_adult', skeleton_horse: '', spider: 'minecraft:entity_spawned',
  chicken: 'minecraft:spawn_adult', pig: 'minecraft:spawn_adult', camel: 'minecraft:spawn_adult',
};
const RIDERS = {
  zombie: ['zombie', 'minecraft:as_adult'], baby_zombie: ['zombie', 'minecraft:as_baby'], husk: ['husk', 'minecraft:as_adult'],
  baby_husk: ['husk', 'minecraft:as_baby'], skeleton: ['skeleton', ''],
};
// Mounts that bring their riders themselves.
const JOCKEYS = {
  'zombie horse with its rider': ['zombie_horse', 'minecraft:spawn_adult_with_rider'],
  'spider with its rider': ['spider', 'minecraft:entity_spawned_with_default_jockey'],
  'strider with its piglin': ['strider', 'spawn_adult_piglin_jockey'],
  'strider with its child': ['strider', 'spawn_adult_parent_jockey'],
  'skeleton horse, trap sprung': ['skeleton_horse', 'minecraft:spring_trap'],
};
const round = (n) => Math.round(n * 1e3) / 1e3;
const summon = (c, kind, offset, event) => c.summon(kind, offset, event && `0 0 ${event}`);
const still = (e) => e?.isValid && e.getComponent('minecraft:health') && e.addEffect('slowness', 2000, { amplifier: 254, showParticles: false });
// Every rider of a mount: its feet against the mount's.
const seated = (c, mount) => {
  const m = mount.location;
  return (mount.getComponent('minecraft:rideable')?.getRiders() ?? []).map((r) => [
    r.typeId.slice(10), !!r.getComponent('minecraft:is_baby'), round(r.location.x - m.x), round(r.location.y - m.y), round(r.location.z - m.z)]);
};
const seats = (mount) => mount.getComponent('minecraft:rideable')?.getSeats().map((s) => [s.position.x, s.position.y, s.position.z].map(round)) ?? 'none';

for (const [name, [rider, born]] of Object.entries(RIDERS))
  for (const [mount, event] of Object.entries(MOUNTS))
    scenarios[`${name} on ${mount}`] = {
      ticks: 60,
      at: {
        0: (c) => (summon(c, mount, [0, 0, 0], event), summon(c, rider, [2, 0, 0], born)),
        2(c) {
          const all = c.entities([[-1, 0, -1], [3, 3, 1]]);
          c.mount = all.find((e) => e.typeId === `minecraft:${mount}`);
          c.rider = all.find((e) => e.typeId === `minecraft:${rider}`);
          [c.mount, c.rider].forEach(still);
        },
        10(c) {
          c.note('seats', seats(c.mount));
          c.note('taken', c.mount.getComponent('minecraft:rideable')?.addRider(c.rider) ?? false);
        },
        20: (c) => c.note('riders', seated(c, c.mount)),
        50: (c) => c.note('riders', seated(c, c.mount)),
      },
    };
// What sits in a minecart, a boat and on a ravager.
const OTHERS = {
  minecart: ['zombie', 'baby_zombie', 'husk', 'skeleton', 'stray', 'villager', 'zombie_villager', 'drowned', 'wither_skeleton', 'piglin', 'witch', 'cow', 'pig', 'sheep', 'chicken', 'creeper', 'spider', 'wolf'],
  boat: ['zombie', 'baby_zombie', 'skeleton', 'villager', 'cow', 'pig', 'sheep', 'chicken', 'creeper'],
  ravager: ['pillager', 'vindicator', 'evocation_illager'],
};
const GROWN = { cow: 'minecraft:ageable_grow_up', pig: 'minecraft:spawn_adult', sheep: 'minecraft:ageable_grow_up', chicken: 'minecraft:spawn_adult',
  villager: 'minecraft:ageable_grow_up', zombie_villager: 'minecraft:as_adult', drowned: 'minecraft:as_adult', wolf: 'minecraft:ageable_grow_up' };
for (const [mount, riders] of Object.entries(OTHERS))
  for (const name of riders) {
    const [rider, born] = RIDERS[name] ?? [name, GROWN[name] ?? ''];
    scenarios[`${name} on ${mount}`] = {
      ticks: 60,
      at: {
        0: (c) => (summon(c, mount, [0, 0, 0], ''), summon(c, rider, [2, 0, 0], born)),
        2(c) {
          const all = c.entities([[-1, 0, -1], [3, 3, 1]]);
          c.mount = all.find((e) => e.typeId === `minecraft:${mount}`);
          c.rider = all.find((e) => e.typeId.startsWith(`minecraft:${rider}`));
          [c.mount, c.rider].forEach(still);
        },
        10(c) {
          c.note('seats', seats(c.mount));
          // A mob beside a boat or a minecart may have got in by itself.
          c.note('in already', seated(c, c.mount).length);
          c.note('taken', c.mount.getComponent('minecraft:rideable')?.addRider(c.rider) ?? false);
        },
        20: (c) => c.note('riders', seated(c, c.mount)),
        50: (c) => c.note('riders', seated(c, c.mount)),
      },
    };
  }
for (const [name, [mount, event]] of Object.entries(JOCKEYS))
  scenarios[name] = {
    ticks: 60,
    at: {
      0: (c) => summon(c, mount, [0, 0, 0], event),
      5(c) {
        c.mounts = c.entities([[-3, 0, -3], [3, 4, 3]]).filter((e) => e.getComponent('minecraft:rideable'));
        c.mounts.forEach(still);
      },
      20: (c) => c.mounts.forEach((m) => c.note(`riders of ${m.typeId.slice(10)}`, [seats(m), seated(c, m)])),
      50: (c) => c.mounts.filter((m) => m.isValid).forEach((m) => c.note(`riders of ${m.typeId.slice(10)}`, [seats(m), seated(c, m)])),
    },
  };
