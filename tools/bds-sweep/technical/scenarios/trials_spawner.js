// B3: trial spawners and the items of ominous ones: every tick of a trial with one player and with two, ordinary, then ominous, and
// from how far one wakes. The packets are in the players' captures.
import { world } from '@minecraft/server';
import { give } from './clicks.js';
import { PLAYERS, RULES, SPOTS, attempt, hold, options as four, place, r, stand, sweep, vec } from './trials.js';

export const options = { ...four, rules: [...RULES, 'domobspawning true', 'domobloot false', 'doimmediaterespawn true'] };
const SPAWNER = [0, 0, 4];
const PLAIN = 1000;
const OMINOUS = 2300;
const WAKES = 20 * 40;
const END = PLAIN + OMINOUS + WAKES;
const FARS = [20, 17, 16, 15.5, 15, 14.75, 14.5, 14.25, 14, 13.75, 13.5, 13, 12, 10];
const born = [];
world.afterEvents.entitySpawn.subscribe(({ entity }) => entity.isValid && entity.typeId !== 'minecraft:player' && born.push([entity, { ...entity.location }, { ...(attempt(() => entity.getVelocity()) ?? {}) }]));
const name = (e) => attempt(() => e.typeId.slice(10)) ?? 'gone';
const gear = (e) => ['Head', 'Chest', 'Legs', 'Feet', 'Mainhand', 'Offhand'].map((slot) => {
  const item = attempt(() => e.getComponent('minecraft:equippable').getEquipment(slot));
  return item ? `${item.typeId.slice(10)}${attempt(() => item.getComponent('minecraft:enchantable').getEnchantments().map((x) => ` ${x.type.id} ${x.level}`).join('')) ?? ''}` : '';
});
export const scenarios = {};
for (const [i, players, egg] of [[0, ['BDSSweep'], 'zombie'], [1, ['Placer1', 'Placer2'], 'zombie'], [3, ['Placer3'], 'skeleton']]) {
  const put = (c) => {
    sweep(c);
    c.fill([-9, 0, -9], [9, 12, 24], 'air');
    c.set(SPAWNER, 'trial_spawner');
    players.forEach((player, n) => stand(c, player, [0.5 + 2 * n, 0, 1.5]));
    give(c, players[0], `minecraft:${egg}_spawn_egg`, 1);
    c.last.clear();
    c.mobs = new Map();
  };
  const click = (c) => {
    c.order(players[0], 'resync');
    c.order(players[0], `use-on ${c.text(SPAWNER)} 2`);
  };
  scenarios[`${players.length} with a ${egg}`] = {
    origin: [SPOTS[i][0], -60, SPOTS[i][1]],
    ticks: END,
    build: (c) => put(c),
    each(c, t) {
      // Monsters of the night are none of its own: it is far enough from its players that few come, and they are named.
      if (t === PLAIN || t === PLAIN + OMINOUS) put(c);
      if (t === 10 || t === PLAIN + 10 || t === PLAIN + OMINOUS + 10) click(c);
      const block = attempt(() => c.block(SPAWNER));
      c.change('state', block ? [attempt(() => block.permutation.getState('trial_spawner_state')), attempt(() => block.permutation.getState('ominous'))] : null);
      const middle = c.at([0.5, 0.5, 4.5]);
      for (let n = born.length - 1; n >= 0; n--) {
        const [e, at, v] = born[n];
        if (Math.abs(at.x - c.origin.x) > 60) continue;
        born.splice(n, 1);
        const type = name(e);
        const kind = attempt(() => e.getComponent('minecraft:item')?.itemStack);
        c.note('came', [type, ...vec(at, middle), ...(v.x === undefined ? [] : vec(v)), ...(kind ? [`${kind.typeId.slice(10)}*${kind.amount}`] : [])]);
        if (type === egg && !c.mobs.has(e.id)) {
          c.mobs.set(e.id, t);
          hold(e);
          c.note('wears', gear(e));
        }
        if (type === 'ominous_item_spawner') (c.hangs ??= []).push([e, t]);
      }
      c.hangs = (c.hangs ?? []).filter(([e, since]) => {
        if (e.isValid) return true;
        c.note('let go after', t - since);
        return false;
      });
      if (t < PLAIN) {
        // Each mob falls after a while.
        for (const [id, since] of c.mobs) if (t - since === 50) attempt(() => world.getEntity(id).applyDamage(1000, { cause: 'entityAttack', damagingEntity: c.player(players[0]) })), c.note('killed', id === undefined ? 0 : t - since);
      } else if (t < PLAIN + OMINOUS) {
        const k = t - PLAIN;
        if (k === 60) c.run(`effect ${players[0]} ${i === 3 ? 'trial_omen' : 'bad_omen'} 600 ${i} true`);
        if (k > 58) c.change('omens', players.map((player) => ['bad_omen', 'trial_omen'].map((id) => attempt(() => { const e = c.player(player).getEffect(id); return e && [id, e.amplifier, Math.round(e.duration / 40)]; }) ?? 0)));
        if (k === 1700) for (const [id] of c.mobs) attempt(() => world.getEntity(id).kill());
        // The rest of them as they come.
        if (k > 1700) for (const [id, since] of c.mobs) if (t - since === 20) attempt(() => world.getEntity(id).kill());
        if (k % 10 === 0) players.forEach((player, n) => place(c, player, [0.5 + 2 * n, 0, 1.5]));
        if (k % 100 === 0) players.forEach((player) => c.run(`effect ${player} instant_health 1 20 true`, false));
      } else {
        const k = t - PLAIN - OMINOUS;
        // It sees nobody at first: the player goes away right after the click and comes back step by step.
        if (k === 11) players.forEach((player, n) => place(c, player, [0.5 + n, 0, 4.5 - 30]));
        if (k >= 60 && (k - 60) % 40 === 0) {
          const far = FARS[(k - 60) / 40];
          if (far) c.note('stands', far), place(c, players[0], [0.5, 0, 4.5 - Math.sqrt(far ** 2 - 0.25)]);
        }
      }
      if (t % 100 === 0) c.mark(`t${t}`);
    },
  };
}
