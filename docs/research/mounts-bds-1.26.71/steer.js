// What a driver's keys do, tick by tick: every key and pair, let go, in the air, on ice, in water and lava, up steps.
import { attempt, board, equip, spot, tame, value } from './lib.js';

const KEYS = { F: [0, 1], B: [0, -1], L: [1, 0], R: [-1, 0], FL: [1, 1], FR: [-1, 1], BL: [1, -1], BR: [-1, -1], half: [0, 0.5] };
const C = [20, 0, 20];

async function mounted(a, kind, at = C, speed) {
  const mount = await a.grown(kind, at, { label: 'mount' });
  const player = a.player([at[0], at[1], at[2] - 2]);
  await a.wait(3);
  tame(mount, player);
  await a.wait(2);
  await equip(a, mount, player);
  player.addEffect('fire_resistance', 6000, { showParticles: false });
  if (speed) a.note('speed set', attempt(() => mount.getComponent('minecraft:movement').setCurrentValue(speed)));
  if (!board(mount, player)) a.errors.push('nobody got on');
  player.setRotation({ x: 0, y: 0 });
  a.note('speed', [value(mount, 'movement'), value(mount, 'underwater_movement'), value(mount, 'lava_movement'), value(mount, 'flying_speed')]);
  await a.wait(5);
  return [mount, player];
}
async function leg(a, mount, player, name, keys, on = 14, off = 12) {
  const rows = [];
  const see = () => {
    const v = mount.getVelocity();
    rows.push([...spot(a, mount), Math.round(v.y * 1e4) / 1e4, Math.round(mount.getRotation().y * 10) / 10, Math.round(mount.getRotation().x * 10) / 10]);
  };
  see();
  if (keys) player.moveRelative(keys[0], keys[1], 1);
  for (let i = 0; i < on; i++) (await a.wait(1), see());
  player.stopMoving();
  for (let i = 0; i < off; i++) (await a.wait(1), see());
  a.note(name, rows);
}
const back = async (a, mount, player, at = C, yaw = 0) => {
  mount.teleport(a.middle(at), { rotation: { x: 0, y: yaw } });
  player.setRotation({ x: 0, y: yaw });
  await a.wait(8);
};
// At night: a zombie horse burns in the sun.
const arena = { size: [40, 12, 40], time: 14000 };
const flat = (kind, speed) => ({
  ...arena,
  run: async (a) => {
    const [mount, player] = await mounted(a, kind, C, speed);
    for (const [name, keys] of Object.entries(KEYS)) {
      await back(a, mount, player);
      await leg(a, mount, player, name, keys);
    }
    // The view turned while going, and up and down.
    for (const [pitch, yaw] of [[40, 0], [-60, 90]]) {
      await back(a, mount, player);
      player.setRotation({ x: pitch, y: yaw });
      await leg(a, mount, player, `F looking ${pitch} ${yaw}`, KEYS.F);
    }
    // From a height, key held or not, taken in the air.
    for (const [name, keys] of [['fall', null], ['fall F', KEYS.F], ['fall B', KEYS.B], ['fall L', KEYS.L]]) {
      await back(a, mount, player);
      mount.teleport(a.middle([C[0], 7, C[2]]), { rotation: { x: 0, y: 0 } });
      await leg(a, mount, player, name, keys, 10, 14);
    }
  },
});
const on = (kind, floor, depth, speed = undefined) => ({
  ...arena,
  build: (a) => a.fill([0, -1, 0], [39, -1, 39], floor[0]) ?? (floor[1] && a.fill([0, 0, 0], [39, depth - 1, 39], floor[1])),
  run: async (a) => {
    const [mount, player] = await mounted(a, kind, C, speed);
    mount.addEffect('fire_resistance', 6000, { showParticles: false });
    await a.wait(40);
    for (const name of ['none', 'F', 'B', 'L']) {
      await back(a, mount, player);
      await a.wait(20);
      await leg(a, mount, player, name, KEYS[name] ?? null, 30, 14);
    }
  },
});
const STEPS = [['slab', 'smooth_stone_slab'], ['one', 'stone'], ['one and a half', 'stone', 'smooth_stone_slab'], ['two', 'stone', 'stone'], ['snow 1', 'snow_layer']];
const steps = (kind) => ({
  ...arena,
  run: async (a) => {
    const [mount, player] = await mounted(a, kind, C, undefined);
    for (const [name, ...blocks] of STEPS) {
      a.fill([0, 0, 24], [39, 3, 39], 'air');
      blocks.forEach((block, y) => a.fill([14, y, 25], [26, y, 39], block));
      await back(a, mount, player);
      await leg(a, mount, player, `step ${name}`, KEYS.F, 45, 5);
    }
  },
});
// Thrown up from under a rider: does it hang in the air at the top?
const thrown = (kind) => ({
  ...arena,
  run: async (a) => {
    const [mount, player] = await mounted(a, kind);
    for (const up of [0.3, 0.5, 0.8]) for (const [name, keys] of [['', null], [' F', KEYS.F]]) {
      await back(a, mount, player);
      mount.applyImpulse({ x: 0, y: up, z: 0 });
      await leg(a, mount, player, `up ${up}${name}`, keys, 36, 4);
    }
  },
});
const AIR = { F: [[0, 1]], B: [[0, -1]], L: [[1, 0]], FL: [[1, 1]], BL: [[1, -1]] };
const ghast = {
  size: [48, 40, 48],
  run: async (a) => {
    const at = [24, 14, 20];
    const [mount, player] = await mounted(a, 'happy_ghast', at);
    for (const [name, [keys]] of Object.entries(AIR)) for (const pitch of name === 'L' ? [0, 45] : [0, 45, -45, 89]) {
      await back(a, mount, player, at);
      player.setRotation({ x: pitch, y: 0 });
      await a.wait(12);
      await leg(a, mount, player, `${name} ${pitch}`, keys, 40, 20);
    }
    for (const yaw of [90, 170, -30]) {
      await back(a, mount, player, at);
      player.setRotation({ x: 30, y: yaw });
      await leg(a, mount, player, `turn ${yaw}`, null, 50, 0);
    }
    await back(a, mount, player, at);
    a.note('jump', player.jump());
    await leg(a, mount, player, 'jump', null, 30, 0);
  },
};
export const scenarios = {
  ...Object.fromEntries(['donkey', 'mule', 'skeleton_horse', 'camel', 'camel_husk'].map((k) => [`flat ${k}`, flat(k)])),
  ...Object.fromEntries([0.1125, 0.2, 0.3375].map((s) => [`flat horse ${s}`, flat('horse', s)])),
  'flat zombie_horse': flat('zombie_horse', 0.24),
  ...Object.fromEntries(['donkey', 'skeleton_horse', 'camel'].flatMap((k) => [
    [`ice ${k}`, on(k, ['packed_ice'], 0)], [`soul_sand ${k}`, on(k, ['soul_sand'], 0)],
    [`water1 ${k}`, on(k, ['stone', 'water'], 1)], [`water3 ${k}`, on(k, ['stone', 'water'], 3)], [`lava3 ${k}`, on(k, ['stone', 'lava'], 3)]])),
  'water3 horse 0.3': on('horse', ['stone', 'water'], 3, 0.3),
  ...Object.fromEntries(['donkey', 'horse', 'mule', 'skeleton_horse', 'zombie_horse', 'camel', 'camel_husk'].map((k) => [`steps ${k}`, steps(k)])),
  ghast, 'thrown donkey': thrown('donkey'), 'thrown horse': thrown('horse'), 'thrown skeleton_horse': thrown('skeleton_horse'), 'thrown camel': thrown('camel'),
};
