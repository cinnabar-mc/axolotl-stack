// D10: a second login of the account that is playing, and one right after it left: which session stays, what the newcomer
// carries, where it stands. The clients' logs hold the reasons they were given.
import { world } from '@minecraft/server';

const P = 'BDSSweep';
export const options = { players: [P], stand: [[8.5, -60, 8.5]], settle: 40, first: [8, 8] };
const said = [];
world.afterEvents.playerJoin.subscribe(({ playerName }) => said.push(['joins', playerName]));
world.afterEvents.playerLeave.subscribe(({ playerName }) => said.push(['leaves', playerName]));
world.afterEvents.playerSpawn.subscribe(({ player, initialSpawn }) => said.push(['spawns', [player.name, initialSpawn]]));
const stones = (player) => {
  const box = player.getComponent('minecraft:inventory')?.container;
  let all = 0;
  for (let i = 0; box && i < box.size; i++) if (box.getItem(i)?.typeId === 'minecraft:stone') all += box.getItem(i).amount;
  return all;
};
export const scenarios = {
  relogin: {
    ticks: 1500,
    unloaded: true,
    build(c) {
      c.run(`gamemode survival ${P}`);
      c.run(`clear ${P}`, false);
      c.run(`give ${P} stone 16`);
    },
    at: {
      // The same identity logs in again while the first plays.
      50: (c) => (c.note('event', 'the same account again'), c.ask('join', P, 0)),
      // Half of the stones thrown away in the tick before it leaves; then back at once.
      600: (c) => c.order(P, 'drop hotbar 0 8'),
      601: (c) => (c.note('event', 'quits'), c.order(P, 'quit')),
      602: (c) => c.ask('join', P, 0),
      // Twice at once.
      1100: (c) => (c.note('event', 'the same account again, twice'), c.ask('join', P, 0), c.ask('join', P, 0)),
    },
    each(c, t) {
      for (const [what, value] of said.splice(0)) c.note(what, value);
      const all = world.getAllPlayers().filter((p) => p.isValid);
      c.change('players', all.map((p) => [p.name, stones(p), Math.round(p.location.x), Math.round(p.location.z)]));
      c.change('on the ground', c.dimension.getEntities({ type: 'minecraft:item' }).map((e) => c.stackOf(e)));
    },
  },
};
