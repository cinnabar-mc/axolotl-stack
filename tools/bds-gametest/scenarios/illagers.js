// Backlog B5, what the scenes of tools/bds-sweep left open on BDS 1.26.71: what makes a calm patrol follower take its weapon up, whether one that
// is only told of a target takes it, and with how many vexes around it an evoker summons more.
const rules = { naturalRegeneration: false, doMobSpawning: false };
const give = (one, effects) => {
  for (const [name, amplifier] of Object.entries(effects)) one.addEffect(name, 20000, { amplifier, showParticles: false });
  return one;
};
const calm = (a, at, label) => {
  const one = a.spawn('pillager', at, { label, spawnEvent: 'minecraft:spawn_as_patrol_follower' });
  one.triggerEvent('minecraft:calm');
  return give(one, { slowness: 255, health_boost: 40, instant_health: 5 });
};
// The villager is 6 blocks off from the start, which makes no calm follower shoot by itself; an arrow says that it is armed again.
const struck = (blow, until = 40) => ({
  rules, ticks: 460, repeat: 4,
  run: async (a) => {
    const one = calm(a, [3, 0, 8], 'follower');
    give(await a.grown('villager_v2', [9, 0, 8], { label: 'villager' }), { slowness: 255, resistance: 255 });
    await a.wait(100);
    a.note('blow');
    const foe = await blow(a, one);
    if (!foe) return;
    await a.until(() => one.getComponent('minecraft:health').currentValue < one.getComponent('minecraft:health').effectiveMax || !foe.isValid, 160);
    a.note('hit');
    if (foe.typeId === 'minecraft:player') foe.disconnect();
    else foe.remove();
  },
});
const foe = (kind, at) => struck(async (a) => a.spawn(kind, at, { label: 'foe' }));
const among = (there) => ({
  rules, ticks: 1100, repeat: 6, size: [32, 8, 32],
  run: async (a) => {
    a.evoker = give(a.spawn('evocation_illager', [16, 0, 16], { label: 'evoker' }), { slowness: 255, resistance: 255 });
    give(await a.grown('villager_v2', [25, 0, 16], { label: 'villager' }), { slowness: 255, resistance: 255 });
    a.old = new Set();
    for (let i = 0; i < there; i++) a.old.add(give(a.spawn('vex', [16, 0, 22], { label: 'old' }), { slowness: 255, weakness: 255 }).id);
  },
  each: (a) => {
    if (!a.old || a.old.size < there) return;
    const near = a.dimension.getEntities({ type: 'minecraft:vex', location: a.at([16, 0, 16]), maxDistance: 24 });
    for (const one of near) if (a.old.has(one.id)) one.teleport(a.middle([16, 0, 22]));
    const fresh = near.filter((one) => !a.old.has(one.id));
    if (fresh.length) (a.note('vexes come', fresh.length), fresh.forEach((one) => one.remove()));
    const fangs = a.dimension.getEntities({ type: 'minecraft:evocation_fang', location: a.at([16, 0, 16]), maxDistance: 24 }).length;
    if (fangs && !a.biting) a.note('fangs');
    a.biting = fangs > 0;
  },
});
export const scenarios = {
  'struck by nothing': { ...struck(async () => undefined) },
  'struck by an iron golem': foe('iron_golem', [1, 0, 8]),
  'struck by a wolf': struck(async (a, one) => { const wolf = a.spawn('wolf', [1, 0, 8], { label: 'foe' }); one.applyDamage(0.5, { cause: 'none' }); wolf.applyDamage(1, { cause: 'entityAttack', damagingEntity: one }); return wolf; }),
  'struck by a player': struck(async (a, one) => { const p = a.player([2, 0, 8], { label: 'foe' }); await a.wait(2); p.attackEntity(one); return p; }),
  'struck by a snowball of a player': struck(async (a, one) => { const p = a.player([3, 0, 12], { label: 'foe' }); a.hold(p, a.item('snowball', 16)); await a.wait(4); p.lookAtLocation({ ...one.location, y: one.location.y + 1 }); await a.wait(4); p.useItemInSlot(0); await a.wait(30); p.disconnect(); return undefined; }),
  'struck by an arrow of a player': struck(async (a, one) => { const p = a.player([3, 0, 12], { label: 'foe' }); a.hold(p, a.item('bow')); p.setItem(a.item('arrow', 16), 1); await a.wait(4); p.lookAtLocation({ ...one.location, y: one.location.y + 1 }); await a.wait(4); p.useItemInSlot(0); await a.wait(24); p.stopUsingItem(); return p; }),
  'told of a target it cannot see': {
    rules, ticks: 260, repeat: 4,
    build: (a) => (a.fill([0, 0, 10], [6, 4, 15], 'stone'), a.fill([1, 0, 11], [5, 3, 14], 'air')),
    run: async (a) => {
      calm(a, [1, 0, 7], 'first');
      calm(a, [2, 0, 12], 'told');
      const villager = give(await a.grown('villager_v2', [14, 0, 7], { label: 'villager' }), { slowness: 255, resistance: 255 });
      await a.wait(60);
      villager.teleport(a.middle([10, 0, 7]));
      a.note('near');
      await a.wait(60);
      a.fill([0, 0, 10], [6, 4, 15], 'air');
      a.note('the room is gone');
    },
  },
  'an evoker among 6 vexes': among(6),
  'an evoker among 7 vexes': among(7),
  'an evoker among 8 vexes': among(8),
};
