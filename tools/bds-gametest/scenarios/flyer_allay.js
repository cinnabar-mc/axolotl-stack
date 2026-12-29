// Allays: whom they bring what, from how far; note blocks; shards; the item back.
const quiet = { rules: { naturalRegeneration: false } };
const held = (allay) => allay.getComponent('minecraft:equippable')?.getEquipment('Mainhand');
const bag = (allay) => {
  const box = allay.getComponent('minecraft:inventory')?.container;
  const item = box?.getItem(0);
  return item ? `${item.typeId.replace('minecraft:', '')}*${item.amount}` : null;
};
// What the tracks do not have: hand and bag of the allay, and what the player has.
const hands = (a) => {
  if (!a.allay?.isValid) return;
  const now = JSON.stringify([held(a.allay)?.typeId ?? null, bag(a.allay), a.owner?.isValid ? a.carried(a.owner) : null]);
  if (now !== a.had) a.note('has', JSON.parse((a.had = now)));
};
// An allay with a cobblestone of `player`'s.
const given = async (a, at, player, item = 'cobblestone') => {
  a.allay = a.spawn('allay', at, { label: 'allay' });
  a.hold(player, a.item(item, 3));
  await a.wait(2);
  a.note('gave', player.interactWithEntity(a.allay));
  await a.wait(2);
};
const drop = (a, at, item = 'cobblestone', amount = 1) => a.dimension.spawnItem(a.item(item, amount), a.middle(at));

// The owner is gone that far before the allay picks anything up.
// Arenas stand 96 apart: one may be 90 long at most.
const bring = (away) => ({
  ...quiet, size: [88, 10, 16], ticks: 420, repeat: 3, each: hands,
  run: async (a) => {
    a.owner = a.player([3, 0, 8]);
    await given(a, [4, 1, 8], a.owner);
    a.owner.teleport(a.middle([4 + away, 0, 8]));
    a.note('gone');
    await a.wait(2);
    drop(a, [4, 0, 8], 'cobblestone', 3);
  },
});

const note = (away, { wool, wait = 0, walled = 'white_wool' } = {}) => ({
  ...quiet, size: [32, 10, 16], ticks: 260, repeat: 3, each: (a) => { hands(a); a.pin?.(); },
  build: (a) => {
    a.set([4 + away, 1, 8], 'noteblock');
    a.set([4 + away, 0, 8], 'dirt');
    if (wool) a.set([4 + wool, 1, 8], walled);
  },
  run: async (a) => {
    a.owner = a.player([3, 0, 12]);
    await given(a, [4, 1, 8], a.owner);
    // In its place until the note is heard; its feet as high as the middle of the block would be.
    a.pin = () => a.allay.teleport(a.middle([4, 1, 8]));
    await a.wait(5 + wait);
    a.set([4 + away, 1, 9], 'redstone_block');
    a.note('note');
    await a.wait(25);
    a.pin = undefined;
    drop(a, [5, 0, 8], 'cobblestone', 3);
    a.note('dropped');
  },
});

// A disc beside it, a shard, and after `again` ticks another for each.
const shard = (away, again) => ({
  ...quiet, size: [32, 8, 16], ticks: again ? again + 60 : 200, repeat: 2,
  each: (a) => { hands(a); a.pin?.(); },
  build: (a) => { if (away !== null) a.set([4 + away, 0, 8], 'jukebox'); },
  run: async (a) => {
    a.owner = a.player([4, 0, 10]);
    a.allay = a.spawn('allay', [4, 0, 8], { label: 'allay' });
    a.pin = () => { if (a.allay.isValid) a.allay.teleport(a.middle([4, 0, 8])); };
    const play = () => { if (away !== null) a.block([4 + away, 0, 8]).getComponent('minecraft:record_player').setRecord('minecraft:music_disc_13', true); };
    play();
    await a.wait(40);
    a.hold(a.owner, a.item('amethyst_shard', 5));
    await a.wait(1);
    const count = () => a.dimension.getEntities({ type: 'minecraft:allay', location: a.middle([4, 0, 8]), maxDistance: 60 }).length;
    a.owner.interactWithEntity(a.allay);
    await a.wait(3);
    a.note('allays', count());
    if (!again) return;
    await a.wait(again - 60 - 44);
    play();
    await a.wait(60);
    a.owner.interactWithEntity(a.allay);
    await a.wait(3);
    a.note('allays again', count());
  },
});

export const scenarios = {
  ...Object.fromEntries([5, 20, 40, 60, 63, 66, 70, 80].map((away) => [`bring ${away}`, bring(away)])),
  ...Object.fromEntries([1, 4, 8, 12, 14, 15, 16, 17, 20].map((away) => [`note ${away}`, note(away)])),
  'note 8 wool': note(8, { wool: 4 }),
  'note 8 stone': note(8, { wool: 4, walled: 'stone' }),
  // How long it stays by a block it heard once, its owner far off.
  'note memory': {
    ...quiet, size: [48, 10, 16], ticks: 1100, repeat: 3, each: hands,
    build: (a) => { a.set([6, 0, 8], 'dirt'); a.set([6, 1, 8], 'noteblock'); },
    run: async (a) => {
      a.owner = a.player([3, 0, 12]);
      await given(a, [4, 1, 8], a.owner);
      a.set([6, 1, 9], 'redstone_block');
      a.note('note');
      await a.wait(10);
      a.owner.teleport(a.middle([42, 0, 8]));
      a.note('gone');
    },
  },
  // Two blocks: the first heard, or the last?
  'note second': {
    ...quiet, size: [32, 10, 16], ticks: 400, repeat: 3, each: hands,
    build: (a) => { for (const x of [4, 14]) { a.set([x, 0, 8], 'dirt'); a.set([x, 1, 8], 'noteblock'); } },
    run: async (a) => {
      a.owner = a.player([9, 0, 13]);
      await given(a, [9, 1, 8], a.owner);
      a.set([4, 1, 9], 'redstone_block');
      a.note('first');
      await a.wait(30);
      a.set([14, 1, 9], 'redstone_block');
      a.note('second');
      await a.wait(30);
      drop(a, [9, 0, 8], 'cobblestone', 3);
    },
  },
  ...Object.fromEntries([1, 5, 8, 9, 10, 11, 12, 15].map((away) => [`shard ${away}`, shard(away)])),
  'shard without a disc': shard(null),
  ...Object.fromEntries([200, 2400, 5950, 5990, 6010, 6050].map((again) => [`shard again ${again}`, shard(2, again)])),
  'shard again 6200': { ...shard(2, 6200), repeat: 8 },
  heals: { ...quiet, ticks: 300, repeat: 2, run: async (a) => { const allay = a.spawn('allay', [8, 1, 8], { label: 'allay' }); await a.wait(3); allay.getComponent('minecraft:health').setCurrentValue(5); } },
  // Given, filled, and taken back with an empty hand.
  'take back': {
    ...quiet, ticks: 200, repeat: 3, each: hands,
    run: async (a) => {
      a.owner = a.player([8, 0, 6]);
      await given(a, [8, 1, 8], a.owner);
      a.allay.getComponent('minecraft:inventory').container.setItem(0, a.item('cobblestone', 4));
      a.note('filled');
      a.owner.getComponent('minecraft:inventory').container.clearAll();
      await a.wait(1);
      a.note('took', a.owner.interactWithEntity(a.allay));
    },
  },
  'another item': {
    ...quiet, ticks: 120, repeat: 2, each: hands,
    run: async (a) => {
      a.owner = a.player([8, 0, 6]);
      await given(a, [8, 1, 8], a.owner);
      a.hold(a.owner, a.item('dirt', 3));
      await a.wait(2);
      a.note('gave', a.owner.interactWithEntity(a.allay));
    },
  },
  // Its reach for items: one so far off.
  ...Object.fromEntries([10, 25, 31, 34].map((away) => [`fetch ${away}`, {
    ...quiet, size: [48, 10, 16], ticks: 400, repeat: 3, each: hands,
    run: async (a) => {
      a.owner = a.player([3, 0, 8]);
      await given(a, [4, 1, 8], a.owner);
      drop(a, [4 + away, 0, 8], 'cobblestone', 2);
      drop(a, [6, 0, 8], 'dirt', 2);
    },
  }])),
  'same kind, other name': {
    ...quiet, ticks: 300, repeat: 2, each: hands,
    run: async (a) => {
      a.owner = a.player([3, 0, 8]);
      await given(a, [4, 1, 8], a.owner, 'iron_sword');
      const named = a.item('iron_sword');
      named.nameTag = 'other';
      a.dimension.spawnItem(named, a.middle([9, 0, 8]));
      a.dimension.spawnItem(a.item('iron_sword'), a.middle([9, 0, 10]));
    },
  },
};
