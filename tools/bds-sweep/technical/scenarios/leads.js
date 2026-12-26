// M4: leads: how far one holds and how it pulls, what a click with a lead, with shears and with a block does on a mob, a
// fence and a knot, sneaking or not, and what becomes of it when the holder dies, spectates or leaves reach. Eight
// players, a scene each at a time.
import { click, hold as hands, options, play, round, spawn as made } from './acts.js';

export { options };
const LENGTH = 90;
const held = (one) => {
  const part = one.isValid ? one.getComponent('minecraft:leashable') : undefined;
  return part?.isLeashed ? part.leashHolder?.typeId?.slice(10) ?? 'something' : 'nothing';
};
const spawn = (c, kind, x, z, still = true) => made(c, kind, x, z, { still });
const lead = (c, player, one) => one.getComponent('minecraft:leashable').leashTo(c.player(player));
const hold = (c, player, item) => hands(c, player, item && [item, item === 'shears' ? 1 : 4]);
const FENCE = [0, 0, 3];
const scenes = [];
const scene = (name, build, acts) => scenes.push({ name, build, acts });
// The player is put so far from a mob it leads, once, and stands there.
for (const kind of ['cow', 'wolf', 'camel', 'happy_ghast'])
  for (const far of kind === 'cow' ? [4, 6, 7, 7.5, 8, 9, 10, 10.5, 10.75, 11, 11.25, 11.5, 12, 12.5, 13, 14, 16] : [6, 8, 10, 11, 11.5, 12, 14, 16])
    scene(`${kind}, holder ${far} away`, (c, p) => (hold(c, p), (c.one = spawn(c, kind, 0.5, 3.5, false)), lead(c, p, c.one)), {
      10: (c, p) => c.run(`tp ${p} ${c.at([0, 0, 0]).x + 0.5} ${c.origin.y} ${c.origin.z + 3.5 - far}`),
    });
// The holder above it, on a block of its own.
for (const kind of ['cow', 'wolf'])
  for (const [far, up] of [[0, 8], [0, 10], [4, 8], [6, 6], [8, 4]])
    scene(`${kind}, holder ${far} away and ${up} up`, (c, p) => (hold(c, p), c.set([0, up - 1, 3 - far], 'stone'), (c.one = spawn(c, kind, 0.5, 3.5, false)), lead(c, p, c.one)), {
      10: (c, p) => c.run(`tp ${p} ${c.at([0, 0, 0]).x + 0.5} ${c.origin.y + up} ${c.origin.z + 3.5 - far}`),
      80: (c) => c.set([0, up - 1, 3 - far], 'air'),
    });
const fence = (tick) => ({ [tick]: (c, p) => c.order(p, `use-on ${c.text(FENCE)} 2`) });
const knot = (c) => c.dimension.getEntities({ type: 'minecraft:leash_knot', location: c.at([0.5, 0.5, 3.5]), maxDistance: 2 })[0];
const cow = (c, p) => (c.one = spawn(c, 'cow', 2.5, 2.5)) && lead(c, p, c.one);
const post = (c) => c.set(FENCE, 'oak_fence');
const tied = (c, p) => (post(c), cow(c, p));
scene('a lead on a cow', (c, p) => (hold(c, p, 'lead'), (c.one = spawn(c, 'cow', 0.5, 2.5))), click(10, (c) => c.one));
scene('a lead on a led cow', (c, p) => (hold(c, p, 'lead'), cow(c, p)), click(10, (c) => c.one));
scene('a hand on a led cow', (c, p) => (hold(c, p), cow(c, p)), click(10, (c) => c.one));
scene('a hand on a led cow, creative', (c, p) => (hold(c, p), c.run(`gamemode creative ${p}`), cow(c, p)), click(10, (c) => c.one));
scene('shears on a led cow', (c, p) => (hold(c, p, 'shears'), cow(c, p)), click(10, (c) => c.one));
scene('a hand on a second cow', (c, p) => (hold(c, p), cow(c, p), (c.other = spawn(c, 'cow', -1.5, 2.5))), click(10, (c) => c.other));
scene('a hand on a second cow, sneaking', (c, p) => (hold(c, p), cow(c, p), (c.other = spawn(c, 'cow', -1.5, 2.5))), { 5: (c, p) => c.order(p, 'sneak on'), ...click(10, (c) => c.other) });
scene('a lead on a second cow, sneaking', (c, p) => (hold(c, p, 'lead'), cow(c, p), (c.other = spawn(c, 'cow', -1.5, 2.5))), { 5: (c, p) => c.order(p, 'sneak on'), ...click(10, (c) => c.other) });
for (const item of [undefined, 'lead', 'stone', 'stick'])
  for (const sneaks of [false, true]) {
    scene(`${item ?? 'a hand'} on a fence with a led cow${sneaks ? ', sneaking' : ''}`, (c, p) => (hold(c, p, item), tied(c, p)), { 5: (c, p) => sneaks && c.order(p, 'sneak on'), ...fence(10) });
    if (item !== 'stick') scene(`${item ?? 'a hand'} on a fence without a mob${sneaks ? ', sneaking' : ''}`, (c, p) => (hold(c, p, item), post(c)), { 5: (c, p) => sneaks && c.order(p, 'sneak on'), ...fence(10) });
  }
// A cow on a knot: tied at tick 10, then the knot is clicked, hit, cut, its fence broken.
const onKnot = (name, item, acts) => scene(name, (c, p) => (hold(c, p, item), tied(c, p)), { ...fence(10), ...acts });
onKnot('a hand on its knot', undefined, click(30, knot));
onKnot('a blow at its knot', undefined, click(30, knot, true));
onKnot('shears on its knot', 'shears', click(30, knot));
onKnot('its fence breaks', undefined, { 30: (c) => c.set(FENCE, 'air') });
onKnot('the cow on the knot is clicked', undefined, click(30, (c) => c.one));
onKnot('the cow on the knot dies', undefined, { 30: (c) => c.one.kill() });
onKnot('a second cow is tied to the fence', undefined, { 20: (c, p) => lead(c, p, (c.other = spawn(c, 'cow', -1.5, 2.5))), ...fence(35) });
onKnot('leading another, a hand on the knot', undefined, { 20: (c, p) => lead(c, p, (c.other = spawn(c, 'cow', -1.5, 2.5))), ...click(35, knot) });
scene('two summoned knots', (c, p) => (hold(c, p), post(c), c.run(`summon leash_knot ${c.text(FENCE)}`, false), c.run(`summon leash_knot ${c.text(FENCE)}`, false)), click(20, knot));
// The holder goes.
scene('the holder dies', (c, p) => (hold(c, p), cow(c, p)), { 10: (c, p) => c.player(p).kill() });
scene('the holder spectates', (c, p) => (hold(c, p), cow(c, p)), { 10: (c, p) => c.run(`gamemode spectator ${p}`) });
scene('the holder goes to another dimension', (c, p) => (hold(c, p), cow(c, p)), { 10: (c, p) => c.run(`execute in the_end run tp ${p} 100 60 0`, false), 60: (c, p) => c.run(`execute in overworld run tp ${p} ${c.text([0, 0, 0])}`, false) });
scene('the led cow dies', (c, p) => (hold(c, p), cow(c, p)), { 10: (c) => c.one.kill() });
scene('the led cow gets a rider', (c, p) => (hold(c, p), (c.one = spawn(c, 'pig', 2.5, 2.5)), lead(c, p, c.one)), { 10: (c) => c.one.triggerEvent('minecraft:on_saddled'), 20: (c, p) => c.one.getComponent('minecraft:rideable')?.addRider(c.player(p)) });

const watch = (name) => (c, player, say) => {
  for (const [mob, one] of c.mobs) {
    say(`${mob} is held by`, held(one));
    if (!one.isValid || !name.includes('holder') || !name.includes('away')) continue;
    say(mob, [...[one.location.x - c.origin.x, one.location.y - c.origin.y, one.location.z - c.origin.z].map(round), Math.round(one.getRotation().y)]);
    const { x, y, z } = one.getVelocity();
    say(`${mob} speed`, [x, y, z].map(round));
  }
  say('knots', c.dimension.getEntities({ type: 'minecraft:leash_knot', location: c.at([0.5, 0.5, 3.5]), maxDistance: 2 }).length);
  say('carried', c.carried(player));
  say('leads on the ground', c.dimension.getEntities({ type: 'minecraft:item', location: c.at([0.5, 0, 0.5]), maxDistance: 18 }).filter((e) => c.stackOf(e).startsWith('lead')).length);
  if (name.includes('fence')) say('fence', [c.describe(FENCE).split('[')[0], c.describe([0, 0, 2]).split('[')[0]]);
};
export const scenarios = play('leads', scenes.map((one) => ({ ...one, watch: watch(one.name) })), LENGTH);
