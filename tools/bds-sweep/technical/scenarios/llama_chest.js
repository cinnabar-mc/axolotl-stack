// Llamas: which slots a tame llama with a carpet and a chest has at strength 1, 3 and 5, and what its rider is sent. BDS draws a
// new strength once a tick, so each scene waits until its llama has the one it wants; its own ticks count from there.
const P = 'BDSSweep';
export const options = { players: [P], stand: [[8.5, -60, 2.5]], spacing: 12, columns: 4, settle: 40 };
export const scenarios = {};
const WAIT = 500;
const LENGTH = 300;
const TRIES = (strength) => [
  // Without a chest: the carpet and a saddle.
  ...['horse:1', 'horse:0', 'level:1', 'level:0'].map((slot) => `place 1 hotbar:0 ${slot}`),
  'place 1 hotbar:2 horse:0',
  undefined,
  // With one: the first slots, the last and the one behind it.
  ...['level:0', 'level:1', 'level:2', `level:${3 * strength - 1}`, `level:${3 * strength}`, `level:${3 * strength + 1}`, 'horse:2'].map((slot) => `place 5 hotbar:1 ${slot}`),
];
[1, 3, 5].forEach((strength, i) => {
  const acts = { 5: (c) => c.note('rides', c.llama.getComponent('minecraft:rideable').addRider(c.player(P))), 14: (c) => c.order(P, 'resync'), 16: (c) => c.order(P, 'open-inventory') };
  let at = 26;
  for (const text of TRIES(strength)) {
    if (text) acts[at] = (c) => (c.note('asks', text), c.order(P, `request ${text} ;`));
    else {
      acts[at] = (c) => c.order(P, 'close-inventory');
      acts[at + 6] = (c) => (c.llama.triggerEvent('minecraft:on_chest'), c.note('event', 'gets a chest'));
      acts[at + 16] = (c) => c.order(P, 'open-inventory');
      at += 16;
    }
    at += 10;
  }
  acts[at] = (c) => c.order(P, 'close-inventory');
  acts[at + 10] = (c) => (c.llama.getComponent('minecraft:rideable').ejectRiders(), c.llama.remove());
  scenarios[`strength ${strength}`] = {
    shift: i * (WAIT + LENGTH),
    ticks: WAIT + LENGTH,
    build(c) {
      c.fill([-2, 0, -2], [2, 1, 2], 'barrier');
      c.fill([-1, 0, -1], [1, 1, 1], 'air');
      c.summon('llama', [0, 0, 0], '0 0 minecraft:spawn_tame_adult');
    },
    each(c, t) {
      if (t === 0) {
        c.llama = c.entities([[-1, 0, -1], [1, 2, 1]]).find((e) => e.typeId === 'minecraft:llama');
        c.run(`clear ${P}`, false);
        c.run(`replaceitem entity ${P} slot.hotbar 0 blue_carpet 3`);
        c.run(`replaceitem entity ${P} slot.hotbar 1 stone 64`);
        c.run(`replaceitem entity ${P} slot.hotbar 2 saddle 1`);
      }
      if (!c.llama?.isValid) return;
      if (c.from === undefined) {
        if (c.llama.getComponent('minecraft:strength').value !== strength) return void (t < WAIT && c.llama.triggerEvent('minecraft:add_attributes'));
        c.from = t;
        c.mark(`strength ${strength}`);
      }
      acts[t - c.from]?.(c);
      if (!c.llama.isValid) return;
      const box = c.llama.getComponent('minecraft:inventory')?.container;
      const held = {};
      for (let n = 0; box && n < box.size; n++) if (box.getItem(n)) held[n] = `${box.getItem(n).typeId.slice(10)}*${box.getItem(n).amount}`;
      c.change('container', box ? [box.size, held] : 'none');
      c.change('carried', c.carried(P));
    },
  };
});
