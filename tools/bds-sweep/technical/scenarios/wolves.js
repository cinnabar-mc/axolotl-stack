// Llamas: a wolf 5 blocks from a llama of strength 1 or 5 (six times each): whether it keeps away or goes for it.
export const options = { spacing: 64, columns: 4, settle: 40, first: [40, 40] };
export const scenarios = {};
for (const strength of [1, 5])
  for (let n = 0; n < 6; n++)
    scenarios[`strength ${strength}, ${n}`] = {
      ticks: 1100,
      build: (c) => c.summon('llama', [0, 0, 0], '0 0 minecraft:spawn_adult'),
      at: {
        0(c) {
          c.llama = c.entities([[-6, 0, -6], [6, 2, 6]]).find((e) => e.typeId === 'minecraft:llama');
          c.llama.addEffect('slowness', 20000, { amplifier: 254, showParticles: false });
        },
      },
      each(c, t) {
        if (!c.wolf) {
          // One draw of the strength counts a tick.
          if (c.llama.getComponent('minecraft:strength').value !== strength) return void c.llama.triggerEvent('minecraft:add_attributes');
          c.llama.teleport(c.at([0.5, 0, 0.5]));
          c.wolf = c.dimension.spawnEntity('minecraft:wolf', c.at([5, 0, 0]), { spawnEvent: 'minecraft:ageable_grow_up' });
          c.from = t;
          return;
        }
        t -= c.from;
        if (t > 500) return;
        if (!c.wolf.isValid || !c.llama.isValid) return c.change('gone', [!c.wolf.isValid, !c.llama.isValid]);
        const [a, b] = [c.wolf.location, c.llama.location];
        if (t % 10 === 0) c.change('distance', Math.round(Math.hypot(a.x - b.x, a.z - b.z) * 10) / 10);
        c.change('health', [c.wolf, c.llama].map((e) => Math.round(e.getComponent('minecraft:health').currentValue)));
      },
    };
