// The ender dragon and the end crystal, what one arena each can answer. A dragon is read in its first ticks, before it flies off.
import { BlockTypes, BlockPermutation, Direction } from '@minecraft/server';
const short = (name) => name.replace(/^minecraft:/, '');
const LIQUID = /water|lava|^minecraft:(air|bubble_column)$/;
const cells = [];
for (let x = -2; x <= 2; x++) for (let y = 0; y <= 2; y++) for (let z = -2; z <= 2; z++) cells.push([8 + x, y, 8 + z]);
export const scenarios = {};
// Every block type inside the box of a dragon's body: which are still there two ticks later, and without a dragon.
for (let part = 0; part < 22; part++) {
  for (const dragon of [true, false]) {
    scenarios[`blocks ${part} ${dragon ? 'dragon' : 'control'}`] = {
      rules: { mobGriefing: true, doTileDrops: true },
      run: async (a) => {
        const names = BlockTypes.getAll().map((type) => type.id).filter((name) => !LIQUID.test(name)).sort();
        if (part === 0) a.note('types', names.length);
        const mine = names.slice(part * cells.length, (part + 1) * cells.length);
        const put = [];
        mine.forEach((name, i) => {
          try {
            a.dimension.setBlockPermutation(a.at(cells[i]), BlockPermutation.resolve(name));
            put.push([name, cells[i]]);
          } catch (error) { a.note('refused', short(name)); }
        });
        const there = put.filter(([name, at]) => a.block(at).typeId === name);
        const one = dragon ? a.spawn('ender_dragon', [8, 0, 8], { label: 'dragon' }) : undefined;
        await a.wait(2);
        a.note('stay', there.filter(([name, at]) => a.block(at).typeId === name).map(([name]) => short(name)));
        a.note('tried', there.length);
        a.note('drops', a.dimension.getEntities({ type: 'minecraft:item', location: a.at([8, 1, 8]), maxDistance: 9 }).length);
        one?.remove();
        a.fill([4, 0, 4], [12, 4, 12], 'air');
      },
    };
  }
}
// A crystal goes off beside or inside a dragon, by offset from its feet.
for (const [x, y, z] of [[0, 0, 0], [0, 2, 0], [2, 1, 0], [4, 0, 0], [6, 0, 0], [7, 0, 0], [8, 0, 0], [9, 0, 0], [10, 0, 0], [11, 0, 0], [12, 0, 0], [13, 0, 0], [0, 0, -6], [0, 0, -9], [0, 0, -12], [0, 0, 9], [0, 5, 0], [0, 7, 0], [0, 9, 0], [7, 0, 7]]) {
  scenarios[`blast ${x} ${y} ${z}`] = {
    walls: false, size: [32, 16, 32], rules: { mobGriefing: false },
    run: async (a) => {
      const crystal = a.spawn('ender_crystal', [16 + x, 1 + y, 16 + z], { label: 'crystal' });
      const player = a.player([1, 0, 1]);
      await a.wait(3);
      const dragon = a.spawn('ender_dragon', [16, 1, 16], { label: 'dragon' });
      await a.wait(1);
      crystal.applyDamage(1, { cause: 'entityAttack', damagingEntity: player });
      a.note('at', [a.local(dragon.location), dragon.getRotation().y]);
      await a.wait(4);
      a.note('lost', 200 - dragon.getComponent('minecraft:health').currentValue);
      dragon.remove();
    },
  };
}
const crystal = (name, run, more = {}) => { scenarios[`crystal ${name}`] = { rules: { mobGriefing: false }, ...more, run }; };
crystal('in the air', async (a) => { a.spawn('ender_crystal', [8, 4, 8], { label: 'crystal' }); await a.wait(60); });
crystal('burns', async (a) => {
  a.set([8, 0, 8], 'obsidian'); a.spawn('ender_crystal', [8, 1, 8], { label: 'crystal' }); await a.wait(60); a.note('cell', a.block([8, 1, 8]).typeId);
});
crystal('chain', async (a) => {
  const player = a.player([1, 0, 8]);
  const [one] = [4, 7, 10].map((x, i) => a.spawn('ender_crystal', [x, 0, 8], { label: `crystal${i}` }));
  await a.wait(5); a.note('hit'); one.applyDamage(1, { cause: 'entityAttack', damagingEntity: player }); await a.wait(20);
});
crystal('struck', async (a) => {
  const player = a.player([6, 0, 8]); const one = a.spawn('ender_crystal', [8, 0, 8], { label: 'crystal' });
  await a.wait(10); a.note('hit'); player.attackEntity(one); await a.wait(20);
});
crystal('tnt', async (a) => { a.spawn('ender_crystal', [8, 0, 8], { label: 'crystal' }); a.run(`summon tnt ${a.text([11, 0, 8])}`); await a.wait(100); });
crystal('arrow', async (a) => {
  a.spawn('ender_crystal', [8, 0, 8], { label: 'crystal' }); await a.wait(3);
  const arrow = a.dimension.spawnEntity('minecraft:arrow', a.at([8.5, 1, 3])); arrow.getComponent('minecraft:projectile').shoot({ x: 0, y: 0, z: 2 }); await a.wait(20);
});
// Where a crystal can be put, by a click on `base` from beside.
for (const [name, base, above, second, face, mob] of [
  ['obsidian', 'obsidian'], ['bedrock', 'bedrock'], ['crying', 'crying_obsidian'], ['stone', 'stone'], ['side', 'obsidian', null, null, 'East'],
  ['water above', 'obsidian', 'water'], ['grass above', 'obsidian', 'short_grass'], ['fire above', 'obsidian', 'fire'], ['stone second', 'obsidian', null, 'stone'],
  ['torch second', 'obsidian', null, 'glass_pane'], ['cow there', 'obsidian', null, null, 'Up', 'cow'], ['item there', 'obsidian', null, null, 'Up', 'item'], ['crystal beside', 'obsidian', null, null, 'Up', 'crystal'],
]) {
  crystal(`placed ${name}`, async (a) => {
    a.set([8, 0, 8], base);
    if (above) a.set([8, 1, 8], above);
    if (second) a.set([8, 2, 8], second);
    if (mob === 'cow') a.spawn('cow', [8, 1, 8]);
    if (mob === 'item') a.dimension.spawnItem(a.item('dirt'), a.middle([8, 1, 8])).clearVelocity();
    if (mob === 'crystal') { a.set([9, 0, 8], base); a.spawn('ender_crystal', [9, 1, 8]); }
    const player = a.player([11, 1, 8]);
    a.set([11, 0, 8], 'stone');
    a.hold(player, a.item('end_crystal', 4));
    await a.wait(5);
    const before = a.dimension.getEntities({ type: 'minecraft:ender_crystal', location: a.middle([8, 1, 8]), maxDistance: 3 }).length;
    player.lookAtLocation(a.middle([8, 1, 8]));
    const used = player.useItemInSlotOnBlock(0, a.at([8, 0, 8]), Direction[face ?? 'Up'], { x: 0.5, y: face ? 0.5 : 1, z: 0.5 });
    await a.wait(5);
    const found = a.dimension.getEntities({ type: 'minecraft:ender_crystal', location: a.middle([8, 1, 8]), maxDistance: 3 });
    a.note('placed', [used, found.length - before, found.map((one) => a.local(one.location)), a.carried(player)]);
  });
}
scenarios['fireball struck'] = {
  walls: false, size: [16, 8, 24], rules: { mobGriefing: false },
  run: async (a) => {
    const player = a.player([8, 0, 4], { look: [8, 1, 20] });
    const ball = a.dimension.spawnEntity('minecraft:dragon_fireball', a.at([8.5, 1.2, 14]));
    a.label(ball, 'ball');
    ball.getComponent('minecraft:projectile').shoot({ x: 0, y: 0, z: -0.6 });
    for (let i = 0; i < 40 && ball.isValid; i++) {
      if (ball.location.z - player.location.z < 3.5) { a.note('hit', player.attackEntity(ball)); break; }
      await a.wait(1);
    }
    await a.wait(20);
  },
};
scenarios['fireball up'] = {
  walls: false,
  run: async (a) => {
    a.player([8, 0, 8]);
    const ball = a.dimension.spawnEntity('minecraft:dragon_fireball', { ...a.at([8.5, 0, 8.5]), y: 300 });
    ball.getComponent('minecraft:projectile').shoot({ x: 0, y: 2, z: 0 });
    let last; for (let i = 0; i < 200 && ball.isValid; i++) { last = ball.location.y; await a.wait(1); }
    a.note('gone above', [last, a.t]);
  },
};
