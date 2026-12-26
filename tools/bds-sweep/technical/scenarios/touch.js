// M4: what a player's click does to every kind that has a rule for it: a renamed name tag, a lead, a second mob to tie the
// led cow to, its own spawn egg, food for a pair; and at which distance the lead of each gives way. `shared.part` picks one.
import { ItemStack } from '@minecraft/server';
import { click, hold, options, play, spawn } from './acts.js';
import { shared } from './shared.js';

export { options };
const one = (c) => c.one;
const part = (mob, name) => (mob?.isValid ? mob.getComponent(`minecraft:${name}`) : undefined);
const holder = (mob) => {
  const lead = part(mob, 'leashable');
  return lead?.isLeashed ? lead.leashHolder?.typeId?.slice(10) ?? 'something' : 'nothing';
};
const others = (c) => c.dimension.getEntities({ location: c.at([0.5, 0, 2.5]), maxDistance: 7, excludeTypes: ['minecraft:player', 'minecraft:xp_orb', 'minecraft:item'] })
  .filter((e) => !c.mobs.some(([, own]) => own.isValid && own.id === e.id))
  .map((e) => [e.typeId.slice(10), e.hasComponent('minecraft:is_baby') ? 'baby' : 'grown', ...['color', 'variant', 'mark_variant'].map((name) => part(e, name)?.value ?? 0)]);
const scenes = [];
const put = (name, build, acts, watch) => scenes.push({ name, build, acts, watch });
const near = (kind) => (['happy_ghast', 'ghast', 'ravager'].includes(kind) ? 4.5 : 2.5);
const lead = (c, p, mob) => part(mob, 'leashable').leashTo(c.player(p));
const PARTS = {
  names() {
    for (const kind of shared.nameable)
      put(kind, (c, p) => {
        hold(c, p, 'name_tag');
        const box = c.player(p).getComponent('minecraft:inventory').container;
        const tag = box.getItem(0);
        tag.nameTag = 'Tagged';
        box.setItem(0, tag);
        c.one = spawn(c, kind, 0.5, near(kind));
      }, click(4, one), (c, p, say) => (say('name', c.one.isValid ? c.one.nameTag : 'gone'), say('carried', c.carried(p))));
  },
  leads() {
    for (const kind of shared.leashable)
      put(kind, (c, p) => (hold(c, p, ['lead', 2]), (c.one = spawn(c, kind, 0.5, near(kind)))), click(4, one), (c, p, say) => (say('held by', holder(c.one)), say('carried', c.carried(p))));
  },
  ties() {
    for (const kind of shared.leashableTo)
      put(kind, (c, p) => {
        hold(c, p);
        c.one = spawn(c, kind, 0.5, near(kind));
        c.led = spawn(c, 'cow', -2, 1.5);
        lead(c, p, c.led);
        c.order(p, 'sneak on');
      }, click(8, one), (c, p, say) => say('the cow is held by', holder(c.led)));
  },
  eggs() {
    for (const [kind, egg] of shared.eggs)
      put(kind, (c, p) => (hold(c, p, [egg, 2]), (c.one = spawn(c, kind, 0.5, near(kind)))), click(4, one), (c, p, say) => (say('born', others(c)), say('carried', c.carried(p)), say('its own look', ['color', 'variant', 'mark_variant'].map((name) => part(c.one, name)?.value ?? 0))));
  },
  // The player is put so far from the feet of a mob it leads, once.
  breaks() {
    for (const kind of shared.leashable)
      for (const far of [11.5, 11.9, 12.1, 12.5, 15.8, 16.2])
        put(`${kind}, ${far}`, (c, p) => (hold(c, p), (c.one = spawn(c, kind, 0.5, 3.5)), lead(c, p, c.one)), {
          6(c, p) {
            // Where it stands now, at the height of its feet.
            const { x, y, z } = c.one.location;
            c.start = y - c.origin.y;
            c.run(`tp ${p} ${x} ${y} ${z - far}`);
          },
        }, (c, p, say) => say('held by', holder(c.one)));
  },
  pairs() {
    for (const [kind, food, event] of shared.pairs)
      for (let n = 0; n < shared.times; n++)
        put(`${kind}, ${n}`, (c, p) => {
          hold(c, p, [food, food.includes('bucket') ? 1 : 8], food.includes("bucket") ? [food, 1] : undefined);
          for (const x of [0, 1.2]) {
            const mob = spawn(c, kind, x, near(kind), { still: false, event });
            part(mob, 'tameable')?.tame?.(c.player(p));
            part(mob, 'tamemount')?.setTamed?.(false);
          }
        }, { ...click(4, (c) => c.mobs[0][1]), 6: (c, p) => food.includes('bucket') && c.order(p, 'select 1'), ...click(9, (c) => c.mobs[1][1]) }, (c, p, say) => {
          say('born', others(c));
          say('carried', c.carried(p));
          say('parents', c.mobs.map(([, mob]) => ['color', 'variant', 'mark_variant'].map((name) => part(mob, name)?.value ?? 0)));
        });
  },
  // The parents get their colours from the player's own hand.
  lambs() {
    for (const [first, second] of [['white', 'black'], ['blue', 'yellow'], ['white', 'red'], ['red', 'yellow'], ['black', 'brown'], ['orange', 'cyan'], ['pink', 'pink']])
      for (let n = 0; n < shared.times; n++)
        put(`${first} and ${second}, ${n}`, (c, p) => {
          hold(c, p, [`${first}_dye`, 2], [`${second}_dye`, 2], ['wheat', 8]);
          for (const x of [0, 1.2]) spawn(c, 'sheep', x, 2.5, { still: false });
        }, {
          ...click(4, (c) => c.mobs[0][1]), 6: (c, p) => c.order(p, 'select 1'), ...click(9, (c) => c.mobs[1][1]), 11: (c, p) => c.order(p, 'select 2'),
          ...click(14, (c) => c.mobs[0][1]), ...click(18, (c) => c.mobs[1][1]), 100: (c, p) => c.order(p, 'select 0'),
        }, (c, p, say) => (say('born', others(c)), say('parents', c.mobs.map(([, mob]) => part(mob, 'color')?.value ?? 0))));
  },
};
PARTS[shared.part]();
export const scenarios = play(`touch ${shared.part}`, scenes, { names: 22, leads: 22, ties: 26, eggs: 22, breaks: 26, pairs: 130, lambs: 130 }[shared.part]);
