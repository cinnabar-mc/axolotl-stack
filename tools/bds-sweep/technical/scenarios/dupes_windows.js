// D3, D4, D6, D7: a stack taken out of a window in the tick something else happens to it: another player takes it too, a
// hopper pulls, the container breaks, burns, is blown up, its carrier dies or is far away, the player dies or leaves
// reach. What all have together is counted before and after: 16 stones are in play.
import { ItemStack } from '@minecraft/server';

const NAMES = ['BDSSweep', 'Placer1', 'Placer2', 'Placer3', 'Placer4', 'Placer5', 'Placer6', 'Placer7'];
export const options = { players: NAMES, stand: NAMES.map((_, i) => [8.5 + 24 * Math.floor(i / 2) + 2 * (i % 2), -60, 8.5, 0, 0]), settle: 40, time: 'noon' };
const LENGTH = 70;
const SPOT = [1, 0, 2];
const total = (c, pair) => {
  const all = { ground: 0, players: 0, boxes: 0 };
  const add = (where, box) => {
    for (let i = 0; box && i < box.size; i++) if (box.getItem(i)?.typeId === 'minecraft:stone') all[where] += box.getItem(i).amount;
  };
  for (const name of pair) add('players', c.player(name)?.getComponent('minecraft:inventory')?.container);
  for (let x = -1; x <= 3; x++) for (let y = -1; y <= 2; y++) for (let z = 1; z <= 4; z++) {
    try {
      add('boxes', c.container([x, y, z]));
    } catch (error) {
      // No container.
    }
  }
  for (const e of c.dimension.getEntities({ location: c.at([1, 0, 2]), maxDistance: 40, excludeTypes: ['minecraft:player'] })) {
    if (Math.abs(e.location.x - c.origin.x) > 11) continue;
    if (e.typeId === 'minecraft:item') all.ground += e.getComponent('minecraft:item').itemStack.typeId === 'minecraft:stone' ? e.getComponent('minecraft:item').itemStack.amount : 0;
    else add('boxes', e.getComponent('minecraft:inventory')?.container);
  }
  return [all.ground + all.players + all.boxes, all];
};
const chest = (c, block = 'chest') => {
  c.set(SPOT, block);
  c.put(SPOT, 0, 'stone', 16);
};
const mount = (kind) => (c) => {
  c.one = c.dimension.spawnEntity(`minecraft:${kind}`, c.at([1.5, kind.includes('minecart') ? 0.36 : 0, 2.5]));
  c.one.addEffect('slowness', 20000, { amplifier: 255, showParticles: false });
  if (kind === 'donkey') (c.one.getComponent('minecraft:tameable') ?? c.one.getComponent('minecraft:tamemount'))?.setTamed?.(false), c.one.triggerEvent('minecraft:on_chest');
  c.one.getComponent('minecraft:inventory').container.setItem(c.one.getComponent('minecraft:inventory').container.size - 1, new ItemStack('minecraft:stone', 16));
};
const open = (c, name) => (c.one?.isValid ? c.order(name, `interact-named ${c.one.id}`) : c.order(name, `use-on ${c.text(SPOT)} 1`));
const take = (c, name, slot = 0, kind = 'level') => c.order(name, `request take 16 ${kind}:${slot} hotbar:${NAMES.indexOf(name) % 2} ;`);
// name: what is built, what happens in the tick of the taking (moved by -2 to 2 ticks), whether both take.
const CASES = {
  'two players take one stack': [chest, () => {}, true],
  'two players take one stack from a barrel': [(c) => chest(c, 'barrel'), () => {}, true, 'barrel'],
  'a hopper pulls': [(c) => (chest(c), c.set([1, -1, 2], 'hopper')), () => {}],
  'the chest breaks': [chest, (c) => c.run(`setblock ${c.text(SPOT)} air destroy`, false)],
  'the chest is replaced': [chest, (c) => c.run(`setblock ${c.text(SPOT)} stone`, false)],
  'the chest is blown up': [chest, (c) => c.dimension.createExplosion(c.at([1.5, 1.5, 2.5]), 4, { breaksBlocks: true })],
  'a piston pushes the chest': [(c) => (chest(c), c.run(`setblock ${c.text([0, 0, 2])} piston ["facing_direction"=4]`)), (c) => c.run(`setblock ${c.text([-1, 0, 2])} redstone_block`, false)],
  'the player dies': [chest, (c, a) => c.player(a).kill()],
  'the player is teleported off': [chest, (c, a) => c.run(`tp ${a} ${c.text([0, 0, 30])}`, false)],
  'the player changes to spectator': [chest, (c, a) => c.run(`gamemode spectator ${a}`, false)],
  'the player is cleared': [chest, (c, a) => c.run(`clear ${a}`, false)],
  'a shulker box breaks': [(c) => chest(c, 'undyed_shulker_box'), (c) => c.run(`setblock ${c.text(SPOT)} air destroy`, false), false, 'shulker'],
  'the chest minecart dies': [mount('chest_minecart'), (c) => c.one.kill()],
  'the chest minecart is hit to pieces': [mount('chest_minecart'), (c) => c.one.applyDamage(20)],
  'the chest boat is hit to pieces': [mount('chest_boat'), (c) => c.one.applyDamage(20)],
  'the chest minecart is teleported off': [mount('chest_minecart'), (c) => c.one.teleport(c.at([1, 0, 32]))],
  'the hopper minecart dies': [mount('hopper_minecart'), (c) => c.one.kill()],
};
export const scenarios = {};
const rounds = Object.entries(CASES).flatMap(([name, parts]) => [-2, -1, 0, 1, 2].map((off) => [`${name}, ${off}`, parts, off]));
for (let station = 0; station < 4; station++) {
  const own = rounds.filter((_, i) => i % 4 === station);
  const pair = NAMES.slice(station * 2, station * 2 + 2);
  scenarios[`station ${station}`] = {
    origin: [8 + 24 * station, -60, 8],
    ticks: own.length * LENGTH + 5,
    each(c, t) {
      const round = own[Math.floor(t / LENGTH)];
      if (!round) return;
      const [name, [build, happen, both, kind], off] = round;
      const k = t % LENGTH;
      const [a, b] = pair;
      if (k === 0) {
        c.dimension.getEntities({ location: c.at([1, 0, 2]), maxDistance: 42, excludeTypes: ['minecraft:player'] }).forEach((e) => Math.abs(e.location.x - c.origin.x) < 11 && e.remove());
        c.fill([-3, 0, 1], [5, 3, 6], 'air').fill([-3, -1, 0], [5, -1, 6], 'stone');
        c.one = undefined;
        pair.forEach((who, i) => {
          c.run(`gamemode survival ${who}`, false);
          c.run(`clear ${who}`, false);
          c.run(`tp ${who} ${c.at([2 * i, 0, 0]).x + 0.5} ${c.origin.y} ${c.origin.z + 0.5} 0 30`, false);
        });
      }
      if (k === 10) {
        build(c);
        pair.forEach((who) => c.order(who, 'select 8'));
      }
      if (k === 14) c.start = total(c, pair);
      if (k === 15) (open(c, a), both && open(c, b));
      if (k === 25) {
        const slot = c.one ? c.one.getComponent('minecraft:inventory').container.size - 1 : 0;
        take(c, a, slot, kind);
        if (both) take(c, b, slot, kind);
      }
      // The request is worked two or three ticks after its order.
      if (k === 27 + off) happen(c, a, b);
      if (k === 40) pair.forEach((who) => c.order(who, 'close-inventory'));
      if (k === LENGTH - 5) c.note(name, [c.start[0], ...total(c, pair)]);
    },
  };
}
