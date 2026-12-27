// Can a SimulatedPlayer ride and steer? Per mount one arena where it is told to walk and jump and one
// where it only sits: what the second does too is the mount's own will.
import { attempt, round } from '../arena.js';

// `tame` for the ones that throw a rider off, `saddle` by the player's own click, `lure` in the hand while riding.
const MOUNTS = {
  horse: { tame: true, saddle: true },
  donkey: { tame: true, saddle: true },
  skeleton_horse: { tame: true, saddle: true },
  camel: { saddle: true },
  llama: { tame: true },
  pig: { saddle: true, lure: 'carrot_on_a_stick' },
  strider: { saddle: true, lure: 'warped_fungus_on_a_stick', on: 'lava' },
  happy_ghast: { saddle: true, gear: 'white_harness' },
  nautilus: { tame: true, saddle: true, on: 'water' },
  boat: { on: 'water' },
  minecart: {},
};

const ride = (kind, { tame, saddle, gear = 'saddle', lure, on }, orders) => ({
  size: orders ? [32, 8, 32] : [16, 8, 16],
  build: (a) => {
    if (!on) return;
    const end = orders ? 31 : 15;
    a.fill([0, 0, 0], [end, on === 'water' ? 1 : 0, end], on);
  },
  run: async (a) => {
    const foot = { water: 2, lava: 1 }[on] ?? 0;
    const [x, z] = orders ? [16, 8] : [8, 8];
    const mount = await a.grown(kind, [x, foot, z], { label: 'mount' });
    if (on) for (let y = 0; y < foot; y++) a.set([x - 2, y, z], 'stone');
    const player = a.player([x - 2, foot, z]);
    if (on === 'lava') player.addEffect('fire_resistance', 6000);
    await a.wait(10);
    if (tame) {
      const wild = mount.getComponent('minecraft:tamemount');
      const pet = mount.getComponent('minecraft:tameable');
      a.note('tame', wild ? wild.tameToPlayer(false, player) : pet ? pet.tame(player) : 'no component');
      await a.wait(2);
    }
    if (saddle) {
      a.hold(player, gear);
      await a.wait(2);
      a.note('saddle by click', player.interactWithEntity(mount));
      await a.wait(3);
      a.note('saddled', attempt(() => mount.hasComponent('minecraft:is_saddled')) ?? null);
    }
    player.setItem(a.item(lure ?? 'stick'), 1, true);
    if (!lure) a.run(`clear "${player.name}" stick`);
    await a.wait(3);
    a.note('mount by click', player.interactWithEntity(mount));
    await a.wait(5);
    const riding = () => Boolean(attempt(() => player.getComponent('minecraft:riding')));
    if (!riding()) {
      try {
        a.note('mount by addRider', mount.getComponent('minecraft:rideable').addRider(player));
      } catch (error) {
        a.note('mount by addRider', `${error}`);
      }
      await a.wait(5);
    }
    a.note('riding', riding());
    // How far the mount went while an order stood.
    const leg = async (name, ticks, order) => {
      const from = { ...mount.location };
      if (orders) order();
      let top = from.y;
      for (let i = 0; i < ticks; i++) {
        await a.wait(1);
        top = Math.max(top, mount.location.y);
      }
      const to = mount.location;
      a.note(`${name}: went`, [round(to.x - from.x), round(top - from.y), round(to.z - from.z)]);
      if (name === 'forward') a.note('input seen', attempt(() => player.inputInfo.getMovementVector()) ?? 'none');
      if (orders) player.stopMoving();
      await a.wait(10);
    };
    await leg('rest', 40, () => {});
    await leg('forward', 50, () => {
      player.setBodyRotation(0);
      player.moveRelative(0, 1, 1);
    });
    await leg('east', 50, () => player.move(1, 0, 1));
    await leg('look east', 40, () => {
      player.lookAtLocation(a.at([200, foot + 1.6, 16]));
      player.moveRelative(0, 1, 1);
    });
    await leg('look north', 40, () => {
      player.lookAtLocation(a.at([mount.location.x - a.origin.x, foot + 1.6, -200]));
      player.moveRelative(0, 1, 1);
    });
    await leg('jump', 20, () => a.note('jump()', player.jump()));
    if (orders) {
      let top = 0;
      const from = mount.location.y;
      const held = [];
      for (let i = 0; i < 20; i++) {
        held.push(player.jump());
        await a.wait(1);
        top = Math.max(top, mount.location.y - from);
      }
      a.note('jump() every tick', { rose: round(top), answered: held.filter(Boolean).length });
    }
    await leg('use item', 20, () => a.note('useItemInSlot()', player.useItemInSlot(1)));
    a.note('still riding', riding());
    if (orders) {
      player.isSneaking = true;
      await a.wait(10);
      a.note('riding after sneak', riding());
      player.isSneaking = false;
      attempt(() => mount.getComponent('minecraft:rideable').ejectRider(player));
      await a.wait(5);
      a.note('riding after ejectRider', riding());
    }
  },
});

export const scenarios = Object.fromEntries(Object.entries(MOUNTS).flatMap(([kind, how]) => [
  [`${kind} steered`, ride(kind, how, true)], [`${kind} idle`, ride(kind, how, false)]]));
