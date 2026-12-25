// T2, C15 and C16: chunks a player has just left are sometimes kept loaded, without ticking, and sometimes gone in the next
// tick. What decides it? A player goes to one new place after another, where one thing stands, stays a while and is taken away; an
// armor stand in the chunk tells when it goes. Every place is visited twice; a second player stays at home the whole time.
import { world } from '@minecraft/server';
import { shared } from './shared.js';

const [A, B] = shared.players;
const HOME = [-3000, -60, -3000];
export const options = { players: shared.players, stand: [HOME, HOME], settle: 40, areas: [], live: true };
const STAY = 100;
const LONGEST = 500;
const put = (name, states) => (c, at) => c.set(at(4, 0, 4), name, states);
const box = (c, at) => c.container(at(4, 0, 4));
const THINGS = {
  'nothing': () => {},
  'nothing, stays 400 ticks': [() => {}, 400],
  'a stone': put('stone'),
  'an empty chest': put('chest'),
  'a chest with a stone': (c, at) => (put('chest')(c, at), box(c, at).setItem(0, c.item('stone', 1))),
  'an idle hopper': put('hopper', { facing_direction: 0 }),
  'a hopper that moves items': (c, at) => {
    c.set(at(4, 0, 4), 'chest').set(at(4, 1, 4), 'hopper', { facing_direction: 0 }).set(at(4, 2, 4), 'chest');
    for (let i = 0; i < 9; i++) c.container(at(4, 2, 4)).setItem(i, c.item('stone', 64));
  },
  'a bed': (c, at) => {
    c.player(A).getComponent('minecraft:inventory').container.setItem(0, c.item('bed'));
    c.click = `use-on ${c.text(at(4, -1, 4))} 1`;
  },
  'an empty frame': (c, at) => c.set(at(5, 0, 4), 'stone').set(at(4, 0, 4), 'frame', { facing_direction: 4 }),
  'a frame with a map': (c, at) => {
    c.set(at(5, 0, 4), 'stone').set(at(4, 0, 4), 'frame', { facing_direction: 4 });
    c.run(`give ${A} filled_map`);
    c.click = `use-on ${c.text(at(4, 0, 4))} 4`;
  },
  'a sign': put('standing_sign'),
  'a burning furnace': (c, at) => {
    put('furnace')(c, at);
    box(c, at).setItem(0, c.item('iron_ore', 64));
    box(c, at).setItem(1, c.item('coal', 64));
  },
  'an item on the ground': (c, at) => c.dimension.spawnItem(c.item('stone', 1), c.at(at(4, 0, 4))),
  'a cow': (c, at) => c.dimension.spawnEntity('minecraft:cow', c.at(at(4, 0, 4))),
  'a clock of observers': (c, at) => c.set(at(4, 0, 4), 'observer', { 'minecraft:facing_direction': 'east' }).set(at(5, 0, 4), 'observer', { 'minecraft:facing_direction': 'west' }),
  'a click on the floor': (c, at) => (c.click = `use-on ${c.text(at(4, -1, 4))} 1`),
  'the spawn point of the one who goes': (c, at) => c.run(`spawnpoint ${A} ${c.text(at(4, 0, 4))}`),
  'the world spawn': (c, at) => c.run(`setworldspawn ${c.text(at(4, 0, 4))}`),
};
// These last: the second player has left by then.
const ALONE = { 'alone in the game, nothing': THINGS.nothing, 'alone in the game, a hopper that moves items': THINGS['a hopper that moves items'] };
Object.assign(THINGS, ALONE);
const names = Object.keys(THINGS).filter((name) => !shared.only || name.includes(shared.only));
const plan = names.flatMap((name, i) => [0, 1].map((visit) => ({ name, visit, x: 1600 + 320 * i, z: 1600 })));
export const scenarios = {
  lingering: {
    origin: [0, -60, 0],
    unloaded: true,
    ticks: plan.length * 1100,
    build: (c) => c.run(`gamemode creative ${A}`),
    each(c, t) {
      c.n ??= 0;
      const p = plan[c.n];
      if (!p) return;
      // Kept places go when their player leaves the game: a new login keeps one case from colouring the next.
      if (c.again) {
        const here = c.player(A);
        if (c.again === 'leave' && !here) {
          c.note('kept until the player had left', !world.getEntity(c.stand));
          c.ask('join', A, 0);
          c.again = 'join';
        } else if (c.again === 'join' && here) (c.again = t + 60), c.run(`gamemode creative ${A}`);
        else if (c.again === t) c.again = undefined;
        return;
      }
      if (p.name in ALONE && c.player(B)) {
        if (!c.sent) c.order(B, 'quit');
        c.sent = true;
        return;
      }
      if (!c.player(A)) {
        c.note('the player is gone', p.name);
        c.n = plan.length;
        return;
      }
      p.began ??= t;
      const k = t - p.began;
      const [make, stay = STAY, to = HOME] = [THINGS[p.name]].flat();
      const at = (x, y, z) => [p.x + x, y, p.z + z];
      if (k === 0) c.run(`tp ${A} ${p.x + 2.5} -60 ${p.z + 2.5} -45 40`);
      if (k === 40 && p.visit === 0) {
        c.click = undefined;
        make(c, at);
        c.stand = c.dimension.spawnEntity('minecraft:armor_stand', c.at(at(12, 0, 12))).id;
      }
      if (k === 55 && c.click) c.order(A, c.click);
      if (k === 75) p.there = c.describe(at(4, 0, 4)).split('[')[0];
      if (k === stay) {
        c.player(A).getComponent('minecraft:inventory').container.clearAll();
        c.run(`tp ${A} ${to.join(' ')}`);
      }
      if (k <= stay + 1) return;
      const loaded = !!world.getEntity(c.stand);
      if (loaded && k < stay + LONGEST) return;
      c.note(`${p.name}, visit ${p.visit + 1}`, [loaded ? `still loaded after ${LONGEST}` : k - stay, p.there]);
      c.n++;
      if (loaded) {
        c.again = 'leave';
        c.order(A, 'quit');
      }
    },
    over: (c) => c.n >= plan.length,
  },
};
