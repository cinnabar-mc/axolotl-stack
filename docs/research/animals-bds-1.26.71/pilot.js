import { attempt, each, far, parts, pet, short } from './animals.js';
const names = (e) => e.getComponents().map((c) => short(c.typeId)).join(' ');
const S = {};
for (const kind of ['wolf', 'cat', 'ocelot', 'fox', 'panda', 'rabbit', 'goat', 'sniffer', 'armadillo', 'polar_bear', 'sulfur_cube'])
  S[`parts ${kind}`] = { run: async (a) => {
    const m = await a.grown(kind, [8, 0, 8], { label: kind });
    a.note('components', names(m));
    await a.wait(60);
    const p = a.player([3, 0, 3]);
    if (kind === 'wolf' || kind === 'cat') {
      a.note('hp wild', m.getComponent('minecraft:health').effectiveMax);
      a.note('tame', m.getComponent('minecraft:tameable').tame(p));
      a.note('after 0', [names(m), m.getComponent('minecraft:health').effectiveMax]);
      for (const n of [1, 1, 5, 20]) { await a.wait(n); a.note('later', [m.getComponent('minecraft:health').currentValue, m.getComponent('minecraft:health').effectiveMax]); }
      a.note('components', names(m));
    }
    if (kind === 'ocelot') { try { m.triggerEvent('minecraft:on_trust'); } catch (e) { a.note('x', String(e)); } await a.wait(3); a.note('trusting', names(m)); }
    if (kind === 'fox') { a.note('holds', attempt(() => m.getComponent('minecraft:equippable')?.getEquipment('Mainhand')?.typeId) ?? 'none'); a.run(`replaceitem entity @e[type=fox,x=${a.at([0,0,0]).x},y=-60,z=${a.at([0,0,0]).z},dx=16,dy=6,dz=16] slot.weapon.mainhand 0 apple`); }
    if (kind === 'armadillo') a.note('state', m.getProperty('minecraft:armadillo_state'));
    if (kind === 'sulfur_cube') { a.hold(p, a.item('stone')); await a.wait(1); a.note('give', p.interactWithEntity(m)); await a.wait(3); a.note('prop', [m.getProperty('minecraft:sulfur_cube_archetype'), names(m), a.carried(p)]); }
    await a.wait(20);
  } };
for (const kind of ['wolf', 'cat']) for (const d of [8, 10.5, 11.5, 12.5, 18])
  S[`follow ${kind} ${d}`] = { size: [32, 6, 16], run: async (a) => {
    const p = a.player([4, 0, 8]);
    const m = await pet(a, kind, [6, 0, 8], p);
    m.teleport({ x: p.location.x + d, y: p.location.y, z: p.location.z });
    a.note('off');
    await a.wait(200);
    a.note('end', far(m.location, p.location));
    m.teleport({ x: p.location.x + d, y: p.location.y, z: p.location.z });
    p.interactWithEntity(m); a.note('clicked');
    await a.wait(100);
    a.note('end', far(m.location, p.location));
  } };
export const scenarios = S;
