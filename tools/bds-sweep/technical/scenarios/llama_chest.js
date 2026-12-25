// Llamas: which slots a tame llama with a carpet and a chest has at strength 1 and 5, and what its rider is sent.
const P = 'BDSSweep';
export const options = { players: [P], stand: [[8.5, -60, 2.5]], spacing: 12, columns: 4, settle: 40 };
export const scenarios = {};
[1, 5].forEach((strength, i) => {
  scenarios[`strength ${strength}`] = {
    shift: i * 170,
    ticks: 170,
    build(c) {
      c.fill([-2, 0, -2], [2, 1, 2], 'barrier');
      c.fill([-1, 0, -1], [1, 1, 1], 'air');
      c.summon('llama', [0, 0, 0], '0 0 minecraft:spawn_tame_adult');
    },
    at: {
      0(c) {
        c.llama = c.entities([[-1, 0, -1], [1, 2, 1]]).find((e) => e.typeId === 'minecraft:llama');
        for (let n = 0; n < 200 && c.llama.getComponent('minecraft:strength').value !== strength; n++) c.llama.triggerEvent('minecraft:add_attributes');
        c.run(`clear ${P}`);
        c.run(`replaceitem entity ${P} slot.hotbar 0 blue_carpet 3`);
        c.run(`replaceitem entity ${P} slot.hotbar 1 stone 64`);
        c.run(`replaceitem entity ${P} slot.hotbar 2 saddle 1`);
      },
      5: (c) => c.note('rides', c.llama.getComponent('minecraft:rideable').addRider(c.player(P))),
      15: (c) => c.mark('without a chest'), 20: (c) => c.order(P, 'open-inventory'),
      35: (c) => c.order(P, 'request place 1 hotbar:0 horse:1 ;'),
      50: (c) => c.order(P, 'close-inventory'),
      60: (c) => c.llama.triggerEvent('minecraft:on_chest'),
      70: (c) => c.mark('with a chest'), 75: (c) => c.order(P, 'open-inventory'),
      90: (c) => c.order(P, 'request place 5 hotbar:1 horse:2 ;'),
      100: (c) => c.order(P, `request place 5 hotbar:1 horse:${1 + 3 * strength} ;`),
      110: (c) => c.order(P, `request place 5 hotbar:1 horse:${2 + 3 * strength} ;`),
      120: (c) => c.order(P, 'request place 1 hotbar:2 horse:0 ;'),
      130: (c) => c.order(P, 'close-inventory'),
      140: (c) => (c.mark('end'), c.llama.getComponent('minecraft:rideable').ejectRiders()),
    },
    each(c) {
      const box = c.llama?.isValid && c.llama.getComponent('minecraft:inventory')?.container;
      const held = {};
      for (let n = 0; box && n < box.size; n++) if (box.getItem(n)) held[n] = `${box.getItem(n).typeId.slice(10)}*${box.getItem(n).amount}`;
      c.change('strength', c.llama?.getComponent('minecraft:strength').value);
      c.change('container', box ? [box.size, held] : 'none');
      c.change('carried', c.carried(P));
    },
  };
});
