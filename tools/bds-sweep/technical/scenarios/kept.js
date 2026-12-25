// M4: what keeps a mob from being taken away: named by a player's tag, holding what it picked up, tamed, led, sheared or
// fed by hand. One player does it from near; then the mob is put 60 to 100 blocks off, or 134, and followed for 2,400 ticks.
import { ItemStack } from '@minecraft/server';

const P = 'BDSSweep';
export const options = { players: [P], stand: [[0.5, -60, 0.5]], settle: 60, time: 'midnight', areas: [], rules: ['dofiretick false'] };
const hold = (c, item, name) => {
  const box = c.player(P).getComponent('minecraft:inventory').container;
  box.clearAll();
  if (!item) return;
  const stack = new ItemStack(`minecraft:${item}`, 1);
  if (name) stack.nameTag = name;
  box.setItem(0, stack);
};
const click = (c, e) => c.order(P, `interact-named ${e.id}`);
// [kind, ticks before what is done, what is done at the first tick, at the second]
const WHO = {
  'zombie, untouched': ['zombie'],
  'zombie, named by a tag': ['zombie', (c) => hold(c, 'name_tag', 'Kept'), click],
  'cow, named by a tag': ['cow', (c) => hold(c, 'name_tag', 'Kept'), click],
  'bat, named by a tag': ['bat', (c) => hold(c, 'name_tag', 'Kept'), click],
  'cow, fed': ['cow', (c) => hold(c, 'wheat'), click],
  'sheep, sheared': ['sheep', (c) => hold(c, 'shears'), click],
  'sheep, dyed': ['sheep', (c) => hold(c, 'blue_dye'), click],
  'cow, led by hand and let go': ['cow', (c) => hold(c, 'lead'), click, (c, e) => e.getComponent('minecraft:leashable').unleash()],
  'cow, milked': ['cow', (c) => hold(c, 'bucket'), click],
  'cow, led and let go by a script': ['cow', (c, e) => (hold(c), e.getComponent('minecraft:leashable').leashTo(c.player(P))), (c, e) => e.getComponent('minecraft:leashable').unleash()],
  'zombie, picked up a sword': ['zombie', (c, e) => c.dimension.spawnItem(new ItemStack('minecraft:iron_sword', 1), e.location)],
  'wolf, tamed': ['wolf', (c, e) => e.getComponent('minecraft:tameable').tame(c.player(P))],
  'pig, saddled': ['pig', (c, e) => e.triggerEvent('minecraft:on_saddled')],
};
const FAR = [60, 80, 100, 134];
const EACH = 40;
const all = [];
for (const [name, acts] of Object.entries(WHO)) for (const far of FAR) all.push([name, far, acts]);
const pen = (c, [x, y, z]) => c.fill([x - 1, y, z - 1], [x + 1, y + 3, z + 1], 'glass').fill([x, y, z], [x, y + 2, z], 'air');
export const scenarios = {
  kept: {
    origin: [0, -60, 0],
    unloaded: true,
    ticks: all.length * EACH + 2500,
    build: (c) => c.run(`gamemode survival ${P}`, false),
    each(c, t) {
      c.mobs ??= [];
      const now = all[Math.floor(t / EACH)];
      const k = t % EACH;
      if (now) {
        const [name, far, [kind, first, second, third]] = now;
        const n = Math.floor(t / EACH);
        if (k === 0) {
          c.fill([-1, 0, 2], [1, 2, 4], 'air');
          c.one = c.dimension.spawnEntity(`minecraft:${kind}`, c.at([0.5, 0, 3]));
          for (let i = 0; i < 30 && c.one.hasComponent('minecraft:is_baby'); i++) {
            c.one.remove();
            c.one = c.dimension.spawnEntity(`minecraft:${kind}`, c.at([0.5, 0, 3]));
          }
          c.one.addEffect('slowness', 20000, { amplifier: 255, showParticles: false });
          c.one.addEffect('resistance', 20000, { amplifier: 255, showParticles: false });
        }
        if (k === 4) first?.(c, c.one);
        if (k === 10) second?.(c, c.one);
        if (k === 20) {
          third?.(c, c.one);
          hold(c);
        }
        if (k === 34) {
          // Each on a ray of its own.
          const turn = (2 * Math.PI * n) / all.length;
          const at = [Math.round(far * Math.sin(turn)), 0, Math.round(far * Math.cos(turn))];
          if (!c.one.isValid || !c.block(at)) c.note(`${name}, ${far}`, c.one.isValid ? 'no place' : 'gone before');
          else {
            pen(c, at);
            c.one.teleport(c.at([at[0] + 0.5, 0, at[2] + 0.5]));
            c.mobs.push({ name: `${name}, ${far}`, one: c.one, since: t, tag: c.one.nameTag });
          }
        }
      }
      for (const mob of c.mobs) {
        if (mob.over) continue;
        const gone = !mob.one.isValid;
        if (!gone && t - mob.since < 2400) continue;
        mob.over = true;
        c.note(mob.name, gone ? t - mob.since : 'stays');
      }
    },
  },
};
