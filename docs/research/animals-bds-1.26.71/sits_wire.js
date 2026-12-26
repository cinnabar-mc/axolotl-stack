// For a recording client: which pets sit when tamed and what gets a sitting one up, how long wolves beg, how often
// a wild cat asks for fish, and how foxes sleep and eat.
import { attempt, each, far, place } from './animals.js';
const id = (a, label, m) => { a.note('id', [label, m.id]); return m; };
export const scenarios = {
  night: { time: 13500, rules: { doDayLightCycle: true }, size: [32, 8, 32], each: (a) => a.mark(`t${a.t}`), build: (a) => a.run(`setblock ${a.text([16, 0, 16])} bed["direction"=1,"head_piece_bit"=false]`), run: async (a) => {
    a.observer([16, 7, 16]); a.run('gamerule playerssleepingpercentage 40'); const p = a.player([13, 0, 16], { label: 'owner' }); id(a, 'owner', p); const m = await a.grown('cat', [10, 0, 12], { label: 'cat' }); id(a, 'cat', m); await a.wait(2); m.getComponent('minecraft:tameable').tame(p); await a.wait(3); p.interactWithEntity(m); await a.wait(20);
    a.mark('bed'); a.note('bed', p.interactWithBlock(a.at([16, 0, 16]))); await a.wait(200); } },
  sits: { size: [54, 8, 54], each: (a) => a.mark(`t${a.t}`), build: (a) => { for (let i = 5; i < 54; i += 6) { a.fill([i, 0, 0], [i, 1, 53], 'glass'); a.fill([0, 0, i], [53, 1, i], 'glass'); } }, run: async (a) => {
    a.observer([26, 12, 26]);
    let n = 0; const at = () => { const p = [(n % 9) * 6 + 2, 0, Math.floor(n / 9) * 6 + 2]; n++; return p; };
    const p = a.player([26, 3, 26], { label: 'owner' }); p.setGameMode('Creative'); p.fly();
    const list = []; for (const [kind, k] of [['wolf', 6], ['cat', 6], ['parrot', 3]]) for (let i = 0; i < k; i++) list.push([`${kind}${i}`, id(a, `${kind}${i}`, await a.grown(kind, at(), { label: `${kind}${i}` }))]);
    await a.wait(10); a.mark('tame'); for (const [, m] of list) m.getComponent('minecraft:tameable').tame(p); await a.wait(20);
    a.mark('sit'); for (const [l, m] of list) if (l.startsWith('wolf')) p.interactWithEntity(m); await a.wait(20);
    const by = async (what, act) => { a.mark(what); for (const [l, m] of list) if (m.isValid) act(m, Number(l.at(-1))); await a.wait(50); };
    const foe = await a.grown('cow', at(), { label: 'foe' });
    await by('hurt', (m, i) => m.applyDamage(1, i % 3 === 0 ? { cause: 'magic' } : i % 3 === 1 ? { cause: 'entityAttack', damagingEntity: foe } : { cause: 'fire' }));
    await a.wait(60);
    // Fresh ones beg and are tempted.
    a.mark('beg'); const q = a.player([26, 0, 40], { label: 'beggar' }); q.isSneaking = true; for (let i = 0; i < 4; i++) id(a, `begs${i}`, await a.grown('wolf', [24 + i * 2 - (i > 2 ? 1 : 0), 0, 38], { label: `begs${i}` }));
    for (let i = 0; i < 4; i++) id(a, `tempted${i}`, await a.grown('cat', [25 + (i % 3), 0, 39], { label: `tempted${i}` }));
    a.hold(q, 'bone'); await a.wait(400); a.mark('fish'); a.hold(q, 'cod'); await a.wait(700);
  } },
  foxes: { size: [54, 8, 54], each: (a) => a.mark(`t${a.t}`), build: (a) => { for (let i = 5; i < 54; i += 6) { a.fill([i, 0, 0], [i, 1, 53], 'glass'); a.fill([0, 0, i], [53, 1, i], 'glass'); } a.fill([0, 4, 0], [35, 4, 53], 'stone'); }, run: async (a) => {
    a.observer([26, 7, 26]);
    let n = 0; const at = () => { const p = [(n % 9) * 6 + 2, 0, Math.floor(n / 9) * 6 + 2]; n++; return p; };
    // Under a roof far enough from each other: foxes do not wake foxes.
    for (let i = 0; i < 54; i++) if (i % 9 < 8) id(a, `${i % 9 < 6 ? 'roof' : 'open'}${i}`, await a.grown('fox', at(), { label: `f${i}` })); else at();
    const { x, z } = a.at([0, 0, 0]); a.mark('apples'); a.run(`replaceitem entity @e[type=fox,x=${x},y=-62,z=${z},dx=54,dy=6,dz=17] slot.weapon.mainhand 0 apple`, false);
    await a.wait(600); a.mark('cow'); const c = await a.grown('cow', [20, 0, 32], { label: 'cow' }); place(a, c, [21.5, 0, 33.5]); await a.wait(200); a.mark('cow gone'); c.remove(); await a.wait(300); a.mark('hurt');
  } },
};
