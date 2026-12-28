// Backlog B5: whose blow fires the events of `on_hurt` and `on_hurt_by_player` on the only two mobs that have both, the blaze and the pillager
// (BDS 1.26.71). The events a mob gets are in the arena's events; `tools/bds-sweep/illager_fixture.py hurts` counts them.
const rules = { naturalRegeneration: false, doMobSpawning: false };
const FOE = { label: 'foe' };
const give = (one, effects) => Object.entries(effects).forEach(([name, amplifier]) => one.addEffect(name, 20000, { amplifier, showParticles: false }));
const body = (one) => ({ ...one.location, y: one.location.y + 1 });
// A real throw: the player holds the item, looks at the mob and uses it.
const thrown = (item) => async (a, one) => {
  const p = a.player([8, 0, 12], FOE);
  a.hold(p, a.item(item, 16));
  await a.wait(4);
  p.lookAtLocation(body(one));
  await a.wait(4);
  a.check(p.useItemInSlot(0), `${item} not thrown`);
};
const TNT = [8, 0, 11];
const BLOWS = {
  'an iron golem': async (a) => a.spawn('iron_golem', [6, 0, 8], FOE),
  'a player': async (a, one) => { const p = a.player([6, 0, 8], FOE); await a.wait(2); p.attackEntity(one); },
  'a snowball of a player': thrown('snowball'),
  'an egg of a player': thrown('egg'),
  'an arrow of a player': async (a, one) => {
    const p = a.player([8, 0, 12], FOE);
    a.hold(p, a.item('bow'));
    p.setItem(a.item('arrow', 16), 1);
    await a.wait(4);
    p.lookAtLocation(body(one));
    await a.wait(4);
    p.useItemInSlot(0);
    await a.wait(25);
    p.stopUsingItem();
  },
  'a snowball of a snow golem': async (a) => a.spawn('snow_golem', [8, 0, 13], FOE),
  'a skeleton': async (a, one) => { const s = a.spawn('skeleton', [8, 0, 12], FOE); s.applyDamage(1, { cause: 'entityAttack', damagingEntity: one }); },
  // Really dropped and really alight. A blaze takes no harm of either: it stands in water instead.
  'a fall': async (a, one) => one.teleport(a.middle([8, 7, 8])),
  'fire': async (a, one) => one.setOnFire(4, true),
  'water': async (a) => a.set([8, 0, 8], 'water'),
  'TNT a player lit': async (a) => {
    const p = a.player([8, 0, 13], FOE);
    give(p, { resistance: 255 });
    a.set(TNT, 'tnt');
    a.hold(p, a.item('flint_and_steel'));
    await a.wait(4);
    a.note('lit', p.useItemInSlotOnBlock(0, a.at(TNT), 'Up'));
  },
  'TNT redstone lit': async (a) => { a.set(TNT, 'tnt'); await a.wait(4); a.set([9, 0, 11], 'redstone_block'); },
  // The mob strikes by hand (a pillager does under water) and the armour strikes back.
  'thorns of a player': async (a, one) => {
    one.removeEffect('weakness');
    if (one.typeId === 'minecraft:pillager') a.fill([5, 0, 6], [10, 3, 10], 'water');
    const p = a.player([7, 0, 8], FOE);
    give(p, { resistance: 255, water_breathing: 0 });
    for (const [slot, piece] of [['Head', 'helmet'], ['Chest', 'chestplate'], ['Legs', 'leggings'], ['Feet', 'boots']])
      a.wear(p, slot, a.item(`netherite_${piece}`, 1, { thorns: 3 }));
  },
};
const play = (kind, blow) => ({
  rules, ticks: 200, repeat: 3,
  run: async (a) => {
    const one = a.spawn(kind, [8, 0, 8], { label: 'struck', ...(kind === 'pillager' ? { spawnEvent: 'minecraft:spawn_as_patrol_follower' } : {}) });
    give(one, { slowness: 255, weakness: 255, health_boost: 40 });
    one.addEffect('instant_health', 5, { amplifier: 5, showParticles: false });
    await a.wait(20);
    a.note('blow');
    await blow(a, one);
  },
});
export const scenarios = Object.fromEntries(['blaze', 'pillager'].flatMap((kind) => Object.entries(BLOWS).map(([name, blow]) => [`${kind} struck by ${name}`, play(kind, blow)])));
