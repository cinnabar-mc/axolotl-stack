// What a SimulatedPlayer can do, one arena per ability. The notes hold what each call answered and what came of it.
import { attempt, round } from '../arena.js';

const small = [12, 6, 12];
const went = (player, from) => ['x', 'y', 'z'].map((axis) => round(player.location[axis] - from[axis]));
// Runs an order for `ticks` and notes how far it took the player.
const leg = async (a, player, name, ticks, order) => {
  const from = { ...player.location };
  const answer = order();
  await a.wait(ticks);
  a.note(name, { answer: answer ?? null, went: went(player, from) });
};
const eyes = (player) => [round(player.getRotation().x), round(player.getRotation().y), round(player.headRotation.x), round(player.headRotation.y)];

export const scenarios = {
  walk: {
    size: [30, 6, 30],
    run: async (a) => {
      const player = a.player([15, 0, 4]);
      await a.wait(10);
      await leg(a, player, 'move', 20, () => player.move(0, 1, 1));
      await leg(a, player, 'stop', 10, () => player.stopMoving());
      player.isSprinting = true;
      await leg(a, player, 'sprint', 20, () => player.move(0, 1, 1));
      player.isSprinting = false;
      player.stopMoving();
      await a.wait(10);
      player.isSneaking = true;
      await leg(a, player, 'sneak', 20, () => player.move(0, 1, 1));
      player.isSneaking = false;
      player.stopMoving();
      await a.wait(10);
      await leg(a, player, 'move at speed 0.3', 20, () => player.move(0, 1, 0.3));
      player.stopMoving();
      await a.wait(10);
      await leg(a, player, 'relative', 20, () => player.moveRelative(0, 1, 1));
      player.stopMoving();
      await a.wait(10);
      await leg(a, player, 'moveToLocation', 60, () => player.moveToLocation(a.middle([5, 0, 5])));
      a.fill([3, 0, 8], [12, 2, 8], 'stone');
      await leg(a, player, 'navigateToLocation', 80, () => player.navigateToLocation(a.middle([5, 0, 12])).isFullPath);
      a.note('ends at', a.local(player.location));
    },
  },
  'jump and look': {
    size: small,
    run: async (a) => {
      const player = a.player([6, 0, 6]);
      await a.wait(10);
      a.note('jump()', player.jump());
      let top = 0;
      for (let i = 0; i < 15; i++) {
        await a.wait(1);
        top = Math.max(top, a.local(player.location)[1]);
      }
      a.note('jumped', top);
      player.lookAtLocation(a.at([12, 1.62, 6.5]));
      await a.wait(5);
      a.note('lookAtLocation east', eyes(player));
      player.setBodyRotation(0);
      await a.wait(5);
      a.note('setBodyRotation 0', eyes(player));
      player.lookAtBlock(a.at([6, 0, 9]));
      await a.wait(5);
      a.note('lookAtBlock', eyes(player));
    },
  },
  ...Object.fromEntries([
    ['attackEntity', 2, (a, player, cow) => player.attackEntity(cow)],
    ['attackEntity from 8 blocks', 8, (a, player, cow) => player.attackEntity(cow)],
    ['attackEntity through a wall', 3, (a, player, cow) => (a.set([6, 0, 4], 'stone'), a.set([6, 1, 4], 'stone'), player.attackEntity(cow))],
    ['attack at 2 blocks', 2, (a, player) => player.attack()],
    ['attack at 5 blocks', 5, (a, player) => player.attack()],
    ['attackEntity while falling', 2, async (a, player, cow) => {
      player.jump();
      await a.until(() => player.getVelocity().y < -0.1, 20);
      return player.attackEntity(cow);
    }],
  ].map(([name, far, act]) => [`sword: ${name}`, {
    size: small,
    run: async (a) => {
      const cow = await a.grown('cow', [6, 0, 2 + far], { label: 'cow' });
      cow.addEffect('slowness', 6000, { amplifier: 250 });
      const player = a.player([6, 0, 2]);
      a.hold(player, 'iron_sword');
      await a.wait(5);
      player.lookAtLocation({ ...cow.location, y: cow.location.y + 0.7 });
      await a.wait(3);
      a.note(name, await act(a, player, cow));
      await a.wait(12);
    },
  }])),
  ...Object.fromEntries(['lookAtEntity', 'lookAtLocation'].map((aim) => [`bow with ${aim}`, {
    size: small,
    run: async (a) => {
      const cow = await a.grown('cow', [6, 0, 10], { label: 'cow' });
      cow.addEffect('slowness', 6000, { amplifier: 250 });
      const player = a.player([6, 0, 2]);
      a.hold(player, 'bow');
      player.setItem(a.item('arrow', 16), 1);
      await a.wait(5);
      if (aim === 'lookAtEntity') player.lookAtEntity(cow);
      else player.lookAtLocation({ ...cow.location, y: cow.location.y + 1 });
      await a.wait(3);
      a.note('looks', eyes(player));
      a.note('useItemInSlot', player.useItemInSlot(0));
      await a.wait(25);
      a.note('stopUsingItem', Boolean(player.stopUsingItem()));
      await a.wait(20);
      a.note('left', a.carried(player));
    },
  }])),
  'milk and food': {
    size: small,
    run: async (a) => {
      const player = a.player([6, 0, 6]);
      player.addEffect('poison', 200);
      a.hold(player, 'milk_bucket');
      await a.wait(5);
      a.note('milk', player.useItemInSlot(0));
      await a.wait(45);
      a.note('after milk', { effects: player.getEffects().length, holds: a.carried(player) });
      player.addEffect('hunger', 200, { amplifier: 200 });
      await a.wait(100);
      const hunger = () => attempt(() => player.getComponent('minecraft:player.hunger').currentValue) ?? null;
      a.note('hunger', hunger());
      player.setItem(a.item('cooked_beef', 2), 1, true);
      await a.wait(2);
      a.note('beef', player.useItemInSlot(1));
      await a.wait(45);
      a.note('after beef', { hunger: hunger(), holds: a.carried(player) });
    },
  },
  ...Object.fromEntries([['held by use', (a, player) => player.useItemInSlot(0)], ['held by sneak', (a, player) => (player.isSneaking = true)], ['not raised', () => null]].map(([name, raise]) => [`shield ${name}`, {
    size: small, repeat: 2,
    run: async (a) => {
      const player = a.player([6, 0, 3], { look: [6, 1, 9] });
      a.hold(player, 'shield');
      await a.wait(5);
      a.note('raise', raise(a, player));
      await a.wait(15);
      a.spawn('skeleton', [6, 0, 9], { label: 'skeleton' }).addEffect('fire_resistance', 6000);
      await a.wait(200);
    },
  }])),
  'blocks': {
    size: small, blocks: [[5, 0, 7], [7, 1, 9]],
    run: async (a) => {
      const player = a.player([6, 0, 6]);
      a.set([6, 0, 8], 'dirt');
      a.hold(player, 'stone');
      await a.wait(5);
      a.note('useItemInSlotOnBlock', player.useItemInSlotOnBlock(0, a.at([6, 0, 8]), 'Up'));
      await a.wait(5);
      a.note('breakBlock', player.breakBlock(a.at([6, 0, 8])));
      await a.wait(40);
      a.set([5, 0, 7], 'lever', { lever_direction: 'up_north_south' });
      await a.wait(2);
      a.note('interactWithBlock', player.interactWithBlock(a.at([5, 0, 7])));
      await a.wait(5);
    },
  },
  'swim': {
    size: small,
    build: (a) => a.fill([0, 0, 0], [11, 3, 11], 'water'),
    run: async (a) => {
      const player = a.player([6, 0, 2]);
      await a.wait(10);
      player.swim();
      await leg(a, player, 'swim', 30, () => player.move(0, 1, 1));
      a.note('isSwimming', player.isSwimming);
    },
  },
  'glide': {
    size: [30, 24, 30],
    run: async (a) => {
      const player = a.player([15, 20, 2]);
      a.wear(player, 'Chest', 'elytra');
      player.setBodyRotation(0);
      await a.wait(5);
      await leg(a, player, 'glide', 20, () => player.glide());
      a.note('isGliding', player.isGliding);
    },
  },
  'fly in creative': {
    size: small,
    run: async (a) => {
      const player = a.player([6, 0, 6], { mode: 'Creative' });
      await a.wait(5);
      await leg(a, player, 'fly', 20, () => player.fly());
      a.note('isFlying', player.isFlying);
    },
  },
  'die and respawn': {
    size: small,
    run: async (a) => {
      const player = a.player([6, 0, 6]);
      await a.wait(5);
      player.kill();
      await a.wait(25);
      a.note('respawn()', player.respawn());
      await a.wait(10);
      a.note('health', attempt(() => player.getComponent('minecraft:health').currentValue) ?? null);
      a.note('at', a.local(player.location));
    },
  },
  // Is a mob far from every player taken away?
  ...Object.fromEntries([['persistent', true], ['not persistent', false]].map(([name, initialPersistence]) => [`mob alone, ${name}`, {
    size: small,
    run: async (a) => {
      const mob = a.spawn('skeleton', [6, 0, 6], { label: 'mob', initialPersistence });
      await a.wait(20);
      a.note('still there', mob.isValid);
    },
  }])),
  'where spawnSimulatedPlayer puts it': {
    size: small,
    run: async (a) => {
      const { spawnSimulatedPlayer } = await import('@minecraft/server-gametest');
      const player = spawnSimulatedPlayer({ ...a.middle([6, 0, 6]), dimension: a.dimension }, `raw_${a.serial}`, 'Survival');
      a.players.push(player);
      await a.wait(2);
      a.note('asked for [6.5, 0, 6.5]', a.local(player.location));
    },
  },
};
