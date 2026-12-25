// V3: how many hits a boat and the minecarts take by hand, with a sword and an axe, how fast they mend, what drops.
const P = 'BDSSweep';
export const options = { players: [P], stand: [[8.5, -60, 6.5, 0, 0]], settle: 40, first: [8, 8], areas: [] };
export const scenarios = {};
const ITEMS = { hand: 'air', 'wooden sword': 'wooden_sword', 'diamond sword': 'diamond_sword', 'wooden axe': 'wooden_axe', 'diamond axe': 'diamond_axe' };
let shift = 0;
const LENGTH = 170;
const trial = (kind, held, gap, mode = 'survival') => {
  const start = shift;
  shift += LENGTH;
  scenarios[`${kind}, ${held}, every ${gap} ticks${mode === 'survival' ? '' : `, ${mode}`}`] = {
    origin: [8, -60, 8],
    shift: start,
    ticks: LENGTH - 2,
    at: {
      0(c) {
        c.run('kill @e[type=item]', false);
        c.run(`gamemode ${mode} ${P}`);
        c.run(`clear ${P}`, false);
        if (ITEMS[held] !== 'air') c.run(`replaceitem entity ${P} slot.hotbar 0 ${ITEMS[held]}`);
        c.order(P, 'select 0');
        c.run(`summon ${kind} v${start} ${c.text([0, 0, 0])}`);
        c.hits = 0;
      },
    },
    each(c, t) {
      const [e] = c.dimension.getEntities({ type: `minecraft:${kind}`, location: c.at([0, 0, 0]), maxDistance: 5 });
      c.change('there', !!e);
      if (e && t >= 20 && (t - 20) % gap === 0 && t < 150) {
        c.order(P, `attack-named v${start}`);
        c.note('hit', ++c.hits);
      }
      c.change('health', e && e.getComponent('minecraft:health')?.currentValue);
      if (t === LENGTH - 4) {
        c.note('drops', c.dimension.getEntities({ location: c.at([0, 0, 0]), maxDistance: 8 }).filter((i) => i.typeId === 'minecraft:item').map((i) => c.stackOf(i)).sort());
        c.note('carried', c.carried(P));
        e?.remove();
      }
    },
  };
};
for (const kind of ['boat', 'minecart']) for (const held of Object.keys(ITEMS)) trial(kind, held, 12);
for (const gap of [5, 20, 30, 45]) (trial('boat', 'hand', gap), trial('minecart', 'hand', gap));
for (const kind of ['tnt_minecart', 'chest_minecart', 'hopper_minecart', 'chest_boat']) trial(kind, 'hand', 12);
for (const kind of ['boat', 'minecart', 'chest_minecart']) trial(kind, 'hand', 12, 'creative');
