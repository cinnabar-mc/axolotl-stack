// B3: how long a survival player takes to break every block, by hand and with a tool: the ticks from BDS's report of the
// hit to its report of the break, and what the break wore off the tool. Eight players work through their own lists.
import { BlockPermutation, ItemStack, system, world } from '@minecraft/server';
import { PLAYERS, PLACES, options as eight, ready, sweep } from './clicks.js';
import { shared } from './shared.js';

export const options = eight;
const CELL = [0, 0, 2];
// The floors tried in turn until the block stands; stone closes every other side but the player's.
const FLOORS = ['stone', 'grass_block', 'farmland', 'sand', 'soul_sand', 'end_stone', 'redstone_block'];
const WAIT = 60;
const events = {};
const damage = (stack) => stack?.getComponent('minecraft:durability')?.damage ?? 0;
let listening = false;
const listen = () => {
  if (listening) return;
  listening = true;
  world.afterEvents.entityHitBlock.subscribe(({ damagingEntity, hitBlock }) => {
    (events[damagingEntity.name] ??= []).push(['hit', system.currentTick, hitBlock.typeId]);
  });
  world.afterEvents.playerBreakBlock.subscribe(({ player, brokenBlockPermutation, itemStackBeforeBreak, itemStackAfterBreak }) => {
    (events[player.name] ??= []).push(['break', system.currentTick, brokenBlockPermutation.type.id, damage(itemStackAfterBreak) - damage(itemStackBeforeBreak)]);
  });
};
const hold = (c, player, tool) => {
  const box = c.player(player).getComponent('minecraft:inventory').container;
  box.clearAll();
  if (tool) box.setItem(0, new ItemStack(`minecraft:${tool}`, 1));
};
const lay = (c, block, floor) => {
  c.fill([-1, 0, 2], [1, 2, 3], 'stone');
  c.set(CELL, 'air');
  c.set([0, -1, 2], floor);
  try {
    c.dimension.runCommand(`setblock ${c.text(CELL)} ${block}`);
  } catch (error) {
    // Two slabs of wool or concrete make a block /setblock does not know.
    try {
      c.block(CELL).setPermutation(BlockPermutation.resolve(`minecraft:${block}`));
    } catch (refusal) {
      // `does not stand` says it.
    }
  }
};
// A hit lights redstone ore, and coral dies while it is broken.
const there = (c, block) => [block, `lit_${block}`, `dead_${block}`].includes(c.describe(CELL).split('[')[0]);
// One step of a player's work a tick; `c.job` is what is going on.
const step = (c, player, jobs) => {
  const job = c.job;
  if (!job) {
    c.n = (c.n ?? -1) + 1;
    if (c.n >= jobs.length) return void (c.over = true);
    const [block, tool, haste, limit] = jobs[c.n];
    c.job = { block, tool, limit, floor: 0, wait: 3, state: 'lay' };
    if (tool !== c.tool) hold(c, player, tool);
    c.tool = tool;
    if (haste !== c.haste) {
      c.run(`effect ${player} clear haste`, false);
      if (haste) c.run(`effect ${player} haste infinite ${haste - 1} true`);
    }
    c.haste = haste;
    lay(c, block, FLOORS[0]);
    return;
  }
  if (job.wait-- > 0) return;
  const done = (value) => {
    c.note(`${job.block} ${job.tool ?? 'hand'}${c.haste ? ` haste${c.haste}` : ''}`, value);
    c.job = undefined;
  };
  if (job.state === 'lay') {
    if (!there(c, job.block)) {
      if (++job.floor === FLOORS.length) return done(`does not stand: ${c.describe(CELL).split('[')[0]}`);
      lay(c, job.block, FLOORS[job.floor]);
      job.wait = 3;
      return;
    }
    events[player] = [];
    c.order(player, `mine ${c.text(CELL)} 2 0`);
    job.state = 'mine';
    job.since = system.currentTick;
    return;
  }
  if (job.state === 'mine') {
    const hit = events[player]?.find(([what]) => what === 'hit');
    const broken = events[player]?.find(([what]) => what === 'break');
    if (!broken && system.currentTick - job.since < job.limit + WAIT) {
      // The block goes before the game says who broke it.
      if (there(c, job.block)) return;
      job.gone ??= system.currentTick;
      if (system.currentTick - Math.max(job.gone, job.since + 5) < 4) return;
    }
    c.order(player, 'stop');
    job.state = 'rest';
    job.wait = 3;
    job.result = broken ? [hit ? broken[1] - hit[1] : null, broken[3], ...(broken[2] === `minecraft:${job.block}` ? [] : [broken[2]])]
      : there(c, job.block) ? `stands after ${system.currentTick - (hit?.[1] ?? job.since)}` : `gone without a break: ${c.describe(CELL).split('[')[0]}`;
    return;
  }
  sweep(c);
  done(job.result);
};
export const scenarios = Object.fromEntries(PLAYERS.map((player, i) => [`breaking ${i}`, {
  origin: [PLACES[i][0], -60, PLACES[i][1]],
  ticks: shared.ticks,
  build(c) {
    listen();
    c.fill([-2, -1, -2], [2, -1, 4], 'stone');
    ready(c, player);
    c.order(player, 'look 0 30');
  },
  each: (c) => c.over || step(c, player, shared.jobs[i]),
  over: (c) => c.over,
}]));
