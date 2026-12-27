// What only a client can ask: the jump key held 1 to 20 inputs, silence, a mount reported where it is not.
// Play one arena at a time with `run.py --observer CLIENT`.
import { world } from '@minecraft/server';
import { attempt, board, equip, save, spot, tame, unseat, value } from './lib.js';

const me = () => world.getPlayers({ name: 'Observer' })[0];
const order = (a, text) => a.run(`tellraw Observer ${JSON.stringify({ rawtext: [{ text: `bds-sweep:${text} ;` }] })}`);
const at = [24, 0, 8];
const scene = (kind, run, more = {}) => ({
  size: [48, 14, 48], ...more,
  run: async (a) => {
    const player = me();
    player.setGameMode('Survival');
    const mount = await a.grown(kind, at, { label: 'mount' });
    player.teleport(a.middle([at[0], at[1], at[2] - 2]));
    await a.wait(30);
    tame(mount, player);
    await a.wait(2);
    const helper = a.player([at[0] - 2, at[1], at[2]], { label: 'helper' });
    await equip(a, mount, helper);
    helper.disconnect();
    await a.wait(2);
    save(a, `wire${a.serial}`, [0, 0, 0], [47, 12, 47]);
    const go = async (place = at) => {
      unseat(mount);
      await a.wait(2);
      mount.teleport(a.middle(place), { rotation: { x: 0, y: 0 } });
      await a.wait(4);
      if (!board(mount, player)) a.errors.push('nobody got on');
      order(a, 'look 0 0');
      await a.wait(8);
    };
    const see = async (name, ticks, each) => {
      const rows = [];
      a.mark(name);
      for (let i = 0; i <= ticks; i++) {
        const v = mount.getVelocity();
        const turn = mount.getRotation();
        rows.push([...spot(a, mount), Math.round(v.y * 1e4) / 1e4, Math.round(turn.y * 10) / 10, Math.round(turn.x * 10) / 10]);
        each?.(i);
        await a.wait(1);
      }
      a.note(name, rows);
    };
    a.note('speed', [value(mount, 'movement'), value(mount, 'health')]);
    await run(a, { mount, player, go, see, say: (text) => order(a, text) });
    unseat(mount);
    player.setGameMode('Spectator');
  },
});
const holds = (list, ahead) => async (a, { go, see, say }) => {
  for (const ticks of list) {
    await go();
    if (ahead) (say(`move ${ahead} 0`), await a.wait(12));
    await see(`${ahead ? 'going ' : ''}jump ${ticks}`, ticks + 22, (i) => i === 0 && say(`jump ${ticks}`));
    say('move 0 0');
    await a.wait(2);
  }
};
const silence = async (a, { go, see, say }) => {
  for (const ticks of [5, 15, 25, 50]) {
    await go();
    await see(`silent ${ticks}`, ticks + 20, (i) => (i === 0 && say('move 1 0'), i === 6 && say(`pause ${ticks}`), i === ticks + 12 && say('move 0 0')));
  }
};
const reports = async (a, { go, see, say }) => {
  for (const off of [100, 300, 450, 550, 800, 1500, 4000]) for (const walking of [false, true]) {
    await go();
    if (walking) (say('move 1 0'), await a.wait(10));
    await see(`off ${off}${walking ? ' walking' : ''}`, 24, (i) => (i === 0 && say(`ride server ${off} 0 0`), i === 16 && say('ride server 0 0 0')));
    say('move 0 0');
    await a.wait(4);
  }
  for (const step of [30, 100, 200, 400]) {
    await go();
    await see(`step ${step}`, 34, (i) => (i === 0 && say(`ride step 0 0 ${step}`), i === 24 && say('ride server 0 0 0')));
  }
  await go();
  await see('hold while driving', 40, (i) => (i === 0 && (say('ride hold'), say('move 1 0')), i === 30 && (say('move 0 0'), say('ride server 0 0 0'))));
  await go();
  await see('unnamed', 30, (i) => (i === 0 && (say('ride silent'), say('move 1 0')), i === 20 && (say('move 0 0'), say('ride names'))));
};
// The view's pitch and what the mount's becomes.
const nods = async (a, { go, see, say }) => {
  for (const pitch of [5, 15, 20, 21, 25, 30, 60, 90, -15, -25, -60, -90]) {
    await go();
    await see(`nod ${pitch}`, 6, (i) => i === 0 && say(`look 0 ${pitch}`));
  }
};
const looks = async (a, { go, see, say, mount }) => {
  for (const [yaw, pitch] of [[0, 40], [0, -80], [90, 0], [175, 20]]) {
    await go();
    await see(`look ${yaw} ${pitch}`, 14, (i) => i === 0 && say(`look ${yaw} ${pitch}`));
  }
  // Keys as sticks give them.
  for (const [f, s] of [[1, 0], [0.5, 0], [-1, 0], [0, 1], [1, 1], [-1, 1]]) {
    await go();
    await see(`move ${f} ${s}`, 24, (i) => (i === 0 && say(`move ${f} ${s}`), i === 14 && say('move 0 0')));
  }
};
const mountUp = (a, mount, height) => {
  const { x, y, z } = mount.location;
  mount.teleport({ x, y: y + height, z });
};
const falls = async (a, { go, see, say, mount }) => {
  // Without a word of the mount: a report of where it was would hold it up there.
  say('ride silent');
  // A key held in the air, let go before and after the landing.
  for (const [ticks, height] of [[4, 5], [10, 2], [24, 4]]) {
    await go();
    await see(`air jump ${ticks} from ${height}`, 60, (i) => {
      if (i === 0) mountUp(a, mount, height);
      if (i === 2) say(`jump ${ticks}`);
    });
  }
  say('ride names');
};
const upwards = async (a, { go, see, say }) => {
  const high = [24, 6, 12];
  for (const [name, orders] of [['jump', ['jump 30']], ['jump ahead', ['jump 30', 'move 1 0']], ['jump looking down ahead', ['look 0 45', 'jump 30', 'move 1 0']], ['ahead', ['move 1 0']], ['back', ['move -1 0']], ['left', ['move 0 1']]]) {
    await go(high);
    await see(name, 50, (i) => (i === 0 && orders.forEach(say), i === 30 && say('move 0 0')));
  }
  await go(high);
  await see('still', 30);
};
// The same jumps by a client that says nothing of its mount: what hangs in the air then is BDS's own doing.
const unnamed = async (a, tools) => {
  tools.say('ride silent');
  await holds([3, 10, 20])(a, tools);
  await holds([10], 1)(a, tools);
  tools.say('ride names');
};
export const scenarios = {
  'unnamed donkey': scene('donkey', unnamed), 'unnamed horse': scene('horse', unnamed),
  'jumps donkey': scene('donkey', holds([1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 16, 18, 20, 30])),
  'jumps going donkey': scene('donkey', holds([1, 3, 6, 10, 11, 12, 20], 1)),
  'jumps going skeleton_horse': scene('skeleton_horse', holds([3, 10], 1)),
  'jumps horse': scene('horse', holds([4, 10, 20])),
  'jumps mule': scene('mule', holds([4, 10])),
  'jumps zombie_horse': scene('zombie_horse', holds([4, 10])),
  'jumps camel_husk': scene('camel_husk', holds([4, 10], 1)),
  'jumps sideways donkey': scene('donkey', holds([10], -1)),
  silence: scene('donkey', silence),
  'silence ghast': scene('happy_ghast', silence), 'silence air': scene('donkey', async (a, { go, see, say, mount }) => {
    await go();
    await see('silent in the air', 60, (i) => (i === 0 && mountUp(a, mount, 8), i === 6 && say('pause 20')));
  }),
  reports: scene('donkey', reports),
  nods: scene('donkey', nods), 'nods camel': scene('camel', nods),
  falls: scene('donkey', falls),
  looks: scene('donkey', looks),
  'ghast up': scene('happy_ghast', upwards),
};
