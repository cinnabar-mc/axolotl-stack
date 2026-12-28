// `/clone ... move`, `replace` and `/structure` of blocks that hold something (reported by the Helix project's public issues for campfires and
// pots, asked here of BDS 1.26.51): what lies on the ground after it, and what both places give when they are broken. The campfires are laid
// by a player, the others filled by a dropper or a script.
const P = 'BDSSweep';
const LENGTH = 42;
export const options = { players: [P], stand: [[8.5, -60, 8.5, 0, 0]], settle: 40, first: [8, 8] };
export const scenarios = {};
const HOLDERS = {
  campfire: (c) => { c.set([0, 0, 2], 'campfire'); c.player(P).getComponent('minecraft:inventory').container.setItem(0, c.item('beef', 3)); return 'beef'; },
  'decorated pot': (c) => { c.set([0, 0, 2], 'decorated_pot'); c.set([-1, 0, 2], 'dropper', { facing_direction: 5 }); c.put([-1, 0, 2], 0, 'diamond', 1); return 'diamond'; },
  chest: (c) => { c.set([0, 0, 2], 'chest'); c.put([0, 0, 2], 0, 'diamond', 5); return 'diamond'; },
  jukebox: (c) => { c.set([0, 0, 2], 'jukebox'); c.set([-1, 0, 2], 'dropper', { facing_direction: 5 }); c.put([-1, 0, 2], 0, 'music_disc_11', 1); return 'music_disc_11'; },
  'chiseled bookshelf': (c) => { c.set([0, 0, 2], 'chiseled_bookshelf'); c.set([-1, 0, 2], 'dropper', { facing_direction: 5 }); c.put([-1, 0, 2], 0, 'book', 1); return 'book'; },
  'shulker box': (c) => { c.set([0, 0, 2], 'undyed_shulker_box'); c.put([0, 0, 2], 0, 'diamond', 5); return 'diamond'; },
};
const lying = (c, item) => c.dimension.getEntities({ type: 'minecraft:item' }).map((e) => e.getComponent('minecraft:item').itemStack)
  .filter((stack) => stack.typeId === `minecraft:${item}`).reduce((sum, stack) => sum + stack.amount, 0);
let n = 0;
for (const [holder, build] of Object.entries(HOLDERS))
  for (const mode of ['masked move', 'replace move', 'replace normal', 'nothing'])
    scenarios[`${holder}, ${mode}`] = {
      origin: [8, -60, 8],
      shift: n++ * LENGTH,
      ticks: LENGTH - 1,
      at: {
        0(c) {
          c.run(`gamemode survival ${P}`, false);
          c.run(`clear ${P}`, false);
          c.fill([-2, 0, 1], [6, 2, 5], 'air');
          for (const e of c.dimension.getEntities({ type: 'minecraft:item' })) e.remove();
          c.item1 = build(c);
        },
        4: (c) => c.order(P, 'resync'),
        8: (c) => (holder === 'campfire' ? c.order(P, `use-on ${c.text([0, 0, 2])} 1`) : holder !== 'chest' && c.set([-1, 1, 2], 'redstone_block')),
        22(c) { c.set([-1, 1, 2], 'air').set([-1, 0, 2], 'air'); c.run(`clear ${P}`, false); c.note('before', lying(c, c.item1)); },
        24: (c) => mode !== 'nothing' && c.run(`clone ${c.text([0, 0, 2])} ${c.text([0, 0, 2])} ${c.text([4, 0, 2])} ${mode}`),
        28: (c) => c.note('on the ground', lying(c, c.item1)),
        30: (c) => { for (const x of [0, 4]) c.run(`setblock ${c.text([x, 0, 2])} air destroy`, false); },
        36: (c) => c.note('all in the end', lying(c, c.item1)),
      },
      blocks: { from: [0, 0, 2], to: [4, 0, 2] },
      states: [],
    };
