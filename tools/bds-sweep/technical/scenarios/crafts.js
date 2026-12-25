// How a craft may be asked for: the grid filled, the craft made and the result taken in one request, in two requests of a
// packet or in two packets, and with either name for the player's own slots. What the player carries tells whether it counted;
// the client's log has BDS's answer. Two gold ingots, each made into nine nuggets, and a log into planks in a 3 by 3 grid.
const P = 'BDSSweep';
export const options = { players: [P], stand: [[8.5, -60, 8.5, 0, 0]], settle: 40, first: [8, 8] };
export const scenarios = {};
const LENGTH = 90;
const NUGGETS = 1346;
const PLANKS = 715;
const TRIALS = {
  'one request, combined': ['request take 2 combined:0 grid:28 ; craft 1346 2 ; consume 2 grid:28@self ; take 18 created:50@self combined:5 ;'],
  'one request, hotbar': ['request take 2 hotbar:0 grid:28 ; craft 1346 2 ; consume 2 grid:28@self ; take 18 created:50@self hotbar:5 ;'],
  'one request, place': ['request place 2 hotbar:0 grid:28 ; craft 1346 2 ; consume 2 grid:28@self ; place 18 created:50@self hotbar:5 ;'],
  'two requests, combined': ['request take 2 combined:0 grid:28 ; | craft 1346 2 ; consume 2 grid:28@prev ; take 18 created:50@self combined:5 ;'],
  'two requests, hotbar': ['request take 2 hotbar:0 grid:28 ; | craft 1346 2 ; consume 2 grid:28@prev ; take 18 created:50@self hotbar:5 ;'],
  'two packets, combined': ['request take 2 combined:0 grid:28 ;', 'request craft 1346 2 ; consume 2 grid:28 ; take 18 created:50@self combined:5 ;'],
  'two packets, hotbar': ['request take 2 hotbar:0 grid:28 ;', 'request craft 1346 2 ; consume 2 grid:28 ; take 18 created:50@self hotbar:5 ;'],
  'two packets, hotbar, place': ['request place 2 hotbar:0 grid:28 ;', 'request craft 1346 2 ; consume 2 grid:28 ; place 18 created:50@self hotbar:5 ;'],
  'two packets, to the cursor': ['request take 2 hotbar:0 grid:28 ;', 'request craft 1346 2 ; consume 2 grid:28 ; take 18 created:50@self cursor:0 ;'],
  'two packets, one crafted of two': ['request take 2 hotbar:0 grid:28 ;', 'request craft 1346 1 ; consume 1 grid:28 ; take 9 created:50@self hotbar:5 ;'],
  'two packets, less taken than made': ['request take 2 hotbar:0 grid:28 ;', 'request craft 1346 2 ; consume 2 grid:28 ; take 9 created:50@self hotbar:5 ;'],
  'two packets, nothing taken': ['request take 2 hotbar:0 grid:28 ;', 'request craft 1346 2 ; consume 2 grid:28 ;'],
  'two packets, not paid': ['request take 2 hotbar:0 grid:28 ;', 'request craft 1346 2 ; take 18 created:50@self hotbar:5 ;'],
  'two packets, paid half': ['request take 2 hotbar:0 grid:28 ;', 'request craft 1346 2 ; consume 1 grid:28 ; take 18 created:50@self hotbar:5 ;'],
  'two packets, taken twice': ['request take 2 hotbar:0 grid:28 ;', 'request craft 1346 2 ; consume 2 grid:28 ; take 18 created:50@self hotbar:5 ; take 18 created:50@self hotbar:6 ;'],
  'by the book': [`request auto ${NUGGETS} 2 ; consume 2 hotbar:0 ; take 18 created:50@self hotbar:5 ;`],
  'by the book, combined': [`request auto ${NUGGETS} 2 ; consume 2 combined:0 ; take 18 created:50@self combined:5 ;`],
  'swap, combined': ['request swap combined:0 combined:5 ;'],
  'swap, hotbar': ['request swap hotbar:0 hotbar:5 ;'],
  'planks, one request, table': [`request take 1 combined:1 grid:32 ; craft ${PLANKS} 1 ; consume 1 grid:32@self ; take 4 created:50@self combined:5 ;`, undefined, 'table'],
  'planks, two packets, table': ['request take 1 hotbar:1 grid:32 ;', `request craft ${PLANKS} 1 ; consume 1 grid:32 ; take 4 created:50@self hotbar:5 ;`, 'table'],
  'swap, nothing in the first': ['request swap combined:5 combined:0 ;'],
  'swap, two stacks': ['request swap combined:0 combined:1 ;'],
  // What is left behind, asked for afterwards: `{tick: order}`.
  'the rest of a craft, asked for next': ['request take 2 combined:0 grid:28 ;', 'request craft 1346 2 ; consume 2 grid:28 ; take 9 created:50@self combined:5 ;', undefined, { 32: 'request take 9 created:50 combined:6 ;' }],
  'left in the grid, the screen closed and opened': ['request take 2 combined:0 grid:28 ;', undefined, undefined, { 48: 'open-inventory', 56: 'resync', 64: 'request take 2 grid:28 combined:6 ;', 76: 'close-inventory' }],
  'left on the cursor, the screen closed and opened': ['request take 2 combined:0 cursor:0 ;', undefined, undefined, { 48: 'open-inventory', 56: 'resync', 64: 'request place 2 cursor:0 combined:6 ;', 76: 'close-inventory' }],
  'left in a table, the screen closed, the inventory opened': ['request take 2 combined:0 grid:32 ;', undefined, 'table', { 48: 'open-inventory', 56: 'resync', 64: 'request take 2 grid:32 combined:6 ;', 76: 'close-inventory' }],
  'left in a table, the screen closed and opened': ['request take 2 combined:0 grid:32 ;', undefined, 'table', { 48: `use-on 8 -60 10 1`, 56: 'resync', 64: 'request take 2 grid:32 combined:6 ;', 76: 'close-inventory' }],
};
Object.entries(TRIALS).forEach(([name, [first, second, table, later = {}]], i) => {
  scenarios[name] = {
    origin: [8, -60, 8],
    shift: i * LENGTH,
    ticks: LENGTH - 2,
    at: {
      0(c) {
        c.run(`gamemode survival ${P}`, false);
        c.run(`clear ${P}`, false);
        c.run(`tp ${P} 8.5 -60 8.5 0 0`);
        c.set([0, 0, 2], 'crafting_table');
        const box = c.player(P).getComponent('minecraft:inventory').container;
        box.setItem(0, c.item('gold_ingot', 2));
        box.setItem(1, c.item('oak_log', 1));
        c.mark(name);
      },
      6: (c) => c.order(P, 'resync'),
      12: (c) => c.order(P, table ? `use-on ${c.text([0, 0, 2])} 1` : 'open-inventory'),
      20: (c) => c.order(P, first),
      26: (c) => second && c.order(P, second),
      36: (c) => c.order(P, 'close-inventory'),
      ...Object.fromEntries(Object.entries(later).map(([tick, text]) => [tick, (c) => c.order(P, text)])),
    },
    each(c, t) {
      if (t < 14) return;
      c.change('carried', c.carried(P));
      c.change('on the cursor', c.player(P).getComponent('minecraft:cursor_inventory')?.item?.typeId ?? 'nothing');
      if (t === LENGTH - 3) c.note('on the ground', c.dimension.getEntities({ type: 'minecraft:item' }).map((e) => c.stackOf(e)));
      if (t === LENGTH - 3) c.dimension.getEntities({ type: 'minecraft:item' }).forEach((e) => e.remove());
    },
  };
});
