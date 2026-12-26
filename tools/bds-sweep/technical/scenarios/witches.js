// M8: witches: what one throws at a survival player 3 to 10 blocks away and when, what it drinks burning, in water, hurt and
// far from its target, what it holds and whether it drops the potion when it dies drinking.
import { world } from '@minecraft/server';
import { hold, options, play, spawn } from './acts.js';
import { shared } from './shared.js';

export { options };
const flying = [];
world.afterEvents.entitySpawn.subscribe(({ entity }) => entity.isValid && entity.typeId === 'minecraft:splash_potion' && flying.push(entity));
const round = (n) => Math.round(n * 100) / 100;
const scenes = [];
const watch = (c, player, say) => {
  const who = c.player(player);
  for (const one of [...flying]) {
    if (one.isValid && Math.hypot(one.location.x - c.origin.x, one.location.z - c.origin.z) > 14) continue;
    flying.splice(flying.indexOf(one), 1);
    if (one.isValid) c.throws = [...(c.throws ?? []), c.t];
    say('throws', (c.n = (c.n ?? 0) + 1));
  }
  say('player has', who.getEffects().map((e) => `${e.typeId.replace('minecraft:', '')} ${e.amplifier} ${e.duration > 40 ? '' : 'ending'}`.trim()).filter((e) => !/^(resistance|health_boost|instant)/.test(e)).sort());
  const w = c.one;
  if (!w.isValid) return void say('witch', 'gone');
  say('witch', { health: round(w.getComponent('minecraft:health').currentValue), effects: w.getEffects().map((e) => e.typeId.replace('minecraft:', '')).filter((e) => !['slowness', 'weakness'].includes(e)).sort() });
  w.addTag('asked');
  let holds = false;
  try {
    holds = c.dimension.runCommand('testfor @e[tag=asked,hasitem={item=potion,location=slot.weapon.mainhand}]').successCount > 0;
  } catch (error) {
    // Nothing in its hand.
  }
  w.removeTag('asked');
  say('holds a potion', holds);
  if (c.killAt === 'drinking' && holds && !c.killed) {
    c.killed = true;
    w.applyDamage(1000);
  }
  say('lies there', c.dimension.getEntities({ type: 'minecraft:item', location: c.at([0.5, 0, 3]), maxDistance: 9 }).map((e) => c.stackOf(e)).filter((s) => s.startsWith('potion')).sort());
};
const scene = (name, far, act, kill) => {
  for (let i = 0; i < shared.times; i++)
    scenes.push({
      name: `${name}, ${i}`,
      build(c, p) {
        c.throws = undefined;
        c.n = 0;
        c.killed = false;
        c.killAt = kill;
        hold(c, p);
        c.run(`effect ${p} clear`, false);
        // Three potions of harming kill a player.
        c.run(`effect ${p} health_boost infinite 20 true`, false);
        c.run(`effect ${p} instant_health 1 10 true`, false);
        c.one = spawn(c, 'witch', 0.5, 0.5 + far);
      },
      acts: act ? { 10: act } : {},
      watch,
    });
};
for (const far of [3, 5, 7, 9, 10]) scene(`${far} blocks`, far);
scene('burning', 6, (c) => c.one.setOnFire(30, true));
scene('hurt', 6, (c) => c.one.getComponent('minecraft:health').setCurrentValue(8));
scene('hurt, dies drinking', 6, (c) => c.one.getComponent('minecraft:health').setCurrentValue(8), 'drinking');
export const scenarios = play('witches', scenes, 260);
