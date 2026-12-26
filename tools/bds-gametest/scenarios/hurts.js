// Backlog B5: whose blow fires the event of `on_hurt` on the only two mobs that have it, the blaze and the pillager (BDS 1.26.71). The events a mob
// gets are in the arena's events.
const rules = { naturalRegeneration: false, doMobSpawning: false };
const BLOWS = {
  'an iron golem': async (a) => a.spawn('iron_golem', [6, 0, 8], { label: 'foe' }),
  'a player': async (a, one) => { const p = a.player([6, 0, 8], { label: 'foe' }); await a.wait(2); p.attackEntity(one); },
  'a snowball of a player': async (a, one) => { const p = a.player([8, 0, 12], { label: 'foe' }); a.hold(p, a.item('snowball', 16)); await a.wait(4); p.lookAtLocation({ ...one.location, y: one.location.y + 1 }); await a.wait(4); p.useItemInSlot(0); },
  'a skeleton': async (a, one) => { const s = a.spawn('skeleton', [8, 0, 12], { label: 'foe' }); s.applyDamage(1, { cause: 'entityAttack', damagingEntity: one }); },
  'fire': async (a, one) => one.applyDamage(1, { cause: 'fall' }),
};
const play = (kind, blow) => ({
  rules, ticks: 160, repeat: 3,
  run: async (a) => {
    const one = a.spawn(kind, [8, 0, 8], { label: 'struck', ...(kind === 'pillager' ? { spawnEvent: 'minecraft:spawn_as_patrol_follower' } : {}) });
    for (const [name, amplifier] of [['slowness', 255], ['weakness', 255], ['health_boost', 40]]) one.addEffect(name, 20000, { amplifier, showParticles: false });
    one.addEffect('instant_health', 5, { amplifier: 5, showParticles: false });
    await a.wait(20);
    await blow(a, one);
  },
});
export const scenarios = Object.fromEntries(['blaze', 'pillager'].flatMap((kind) => Object.entries(BLOWS).map(([name, blow]) => [`${kind} struck by ${name}`, play(kind, blow)])));
