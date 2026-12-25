// M14: what golems are built of: the iron one's T, the snow one's pile and the copper one's block, every way round, finished with a pumpkin by a
// player, a dispenser or a command; what may stand in the corners of the T; where the golem comes and what is left.
import { world } from '@minecraft/server';
import { aim, give, options as eight, shifts } from './clicks.js';

export const options = { ...eight, rules: ['mobgriefing false'] };
const came = [];
world.afterEvents.entitySpawn.subscribe(({ entity }) => {
  if (!entity.isValid || !/_golem$/.test(entity.typeId)) return;
  came.push([entity.typeId.slice(10), { ...entity.location }, Math.round(entity.getRotation().y)]);
  entity.remove();
});
const LENGTH = 24;
const BODY = [0, 1, 3];
const add = (a, b, n = 1) => a.map((v, i) => v + n * b[i]);
const WAYS = { up: [0, 1, 0], down: [0, -1, 0], 'to the player': [0, 0, -1], away: [0, 0, 1], left: [1, 0, 0], right: [-1, 0, 0] };
const FACE = { up: 1, down: 0, 'to the player': 2, away: 3, left: 5, right: 4 };
// Every arm axis square to the head's way.
const ARMS = { x: [1, 0, 0], y: [0, 1, 0], z: [0, 0, 1] };
const cases = [];
const golem = (name, way, cells, more = {}) => cases.push({ name, way, cells, head: 'carved_pumpkin', by: 'player', ...more });
const iron = (way, axis) => {
  const [d, a] = [WAYS[way], ARMS[axis]];
  return [BODY, add(BODY, d, -1), add(BODY, a), add(BODY, a, -1)].map((cell) => [cell, 'iron_block']);
};
for (const way of Object.keys(WAYS)) {
  for (const axis of Object.keys(ARMS)) if (!add(WAYS[way], ARMS[axis]).some((v) => Math.abs(v) === 2) && !add(WAYS[way], ARMS[axis], -1).some((v) => Math.abs(v) === 2)) golem(`iron, head ${way}, arms along ${axis}`, way, iron(way, axis));
  golem(`snow, head ${way}`, way, [[BODY, 'snow'], [add(BODY, WAYS[way], -1), 'snow']]);
  golem(`copper, head ${way}`, way, [[BODY, 'copper_block']]);
}
for (const corner of [[1, 1], [1, -1]]) for (const block of ['stone', 'glass', 'short_grass', 'water', 'torch']) golem(`iron, ${block} ${corner[1] > 0 ? 'beside the head' : 'beside the foot'}`, 'up', [...iron('up', 'x'), [add(add(BODY, ARMS.x, corner[0]), WAYS.up, corner[1]), block]]);
for (const head of ['lit_pumpkin', 'pumpkin']) for (const [kind, cells] of [['iron', iron('up', 'x')], ['snow', [[BODY, 'snow'], [add(BODY, WAYS.up, -1), 'snow']]], ['copper', [[BODY, 'copper_block']]]]) golem(`${kind}, ${head}`, 'up', cells, { head });
for (const by of ['a dispenser', '/setblock']) for (const [kind, cells] of [['iron', iron('up', 'x')], ['snow', [[BODY, 'snow'], [add(BODY, WAYS.up, -1), 'snow']]], ['copper', [[BODY, 'copper_block']]]]) golem(`${kind}, by ${by}`, 'up', cells, { by });
for (const block of ['exposed_copper', 'weathered_copper', 'oxidized_copper', 'waxed_copper', 'waxed_oxidized_copper', 'cut_copper', 'copper_bulb']) golem(`copper, of ${block}`, 'up', [[BODY, block]]);
for (const block of ['gold_block', 'raw_iron_block']) golem(`iron, a foot of ${block}`, 'up', iron('up', 'x').map(([cell, name], i) => [cell, i === 1 ? block : name]));

export const scenarios = shifts('golems', cases, LENGTH, () => {}, (c, one, k, player) => {
  const head = add(BODY, WAYS[one.way]);
  if (k === 0) {
    c.fill([-3, 0, 1], [3, 6, 7], 'air').fill([-3, -1, 1], [3, -1, 7], 'stone');
    c.run(`tp ${player} ${c.at([0, 0, 0]).x + 0.5} ${c.origin.y} ${c.origin.z + 0.5}`, false);
    if (one.by === 'player') give(c, player, `minecraft:${one.head}`);
  }
  if (k === 3) {
    for (const [cell, block] of one.cells) c.run(`setblock ${c.text(cell)} ${block}`, false);
    if (one.by === 'player') aim(c, player, { yaw: 0, pitch: 10 });
  }
  if (k === 8) {
    if (one.by === '/setblock') c.run(`setblock ${c.text(head)} ${one.head}`);
    else if (one.by === 'player') c.order(player, `use-on ${c.text(BODY)} ${FACE[one.way]}`);
    else {
      c.run(`setblock ${c.text(add(head, WAYS[one.way]))} dispenser ["facing_direction"=0]`);
      c.put(add(head, WAYS[one.way]), 0, one.head, 1);
      c.run(`setblock ${c.text(add(head, WAYS[one.way], 2))} redstone_block`);
    }
  }
  if (k === LENGTH - 1) {
    const mine = came.filter(([, { x, z }]) => Math.abs(x - c.origin.x) < 9 && Math.abs(z - c.origin.z - 3) < 9);
    for (const golem of mine) came.splice(came.indexOf(golem), 1);
    const corner = c.at(BODY);
    const r = (n) => Math.round(n * 1e3) / 1e3;
    c.note(one.name, [mine.map(([kind, { x, y, z }, yaw]) => [kind, r(x - corner.x), r(y - corner.y), r(z - corner.z), yaw]), c.describe(BODY), c.describe(head).split('[')[0]]);
  }
});
