// Every block (in its default state) under a shulker, and over one's opening: a stone wall to the north takes it when the block does not hold it or shuts it in, which the actor
// data tells (the side, 65). Nothing here is left to chance. The last cells ask which side it takes when it has several.
import { BlockPermutation, BlockTypes } from '@minecraft/server';
import { EYE, RULES, attempt, clean, shulker, tick, watch } from './shulkers.js';
export const options = { players: [EYE], stand: [[0.5, -40, 0.5, 0, 0]], settle: 40, time: 'midnight', areas: [[-80, -64, 79, 63]], rules: [...RULES, 'tntexplodes false'] };
const SKIP = /^minecraft:(air|client_request|info_update|reserved|moving_block|piston_arm|sticky_piston_arm|portal|end_portal|end_gateway|invisible_bedrock|element_|hard_.*glass|unknown|glowingobsidian|netherreactor|chemical|.*_command_block|command_block|structure_block|jigsaw|deny|allow|border_block|camera|underwater_torch|underwater_tnt|colored_torch|compound|material_reducer|lab_table)/;
let all = [], list = [];
const fetch = () => { all = BlockTypes.getAll().map((b) => b.id).filter((id) => !SKIP.test(id)).sort();
list = [...all.map((id) => ['under', id]), ...all.map((id) => ['over', id])]; };
const W = 15, H = 10, STEP = 6, ROUND = 24, N = W * H;
const DIR = { D: [0, -1, 0], U: [0, 1, 0], N: [0, 0, -1], S: [0, 0, 1], W: [-1, 0, 0], E: [1, 0, 0] };
// Holders beside it once the floor is gone.
const TURNS = ['NE', 'NW', 'SE', 'SW', 'UN', 'UE', 'UW', 'US', 'NEU', 'SWU', 'DN', 'DE', 'E', 'W', 'U', 'N', 'S'];
export const scenarios = { solids: {
  origin: [0, -58, 0], ticks: 520, over: (c) => c.turned,
  build(c) { fetch(); clean(c); watch(c); c.note('blocks', all.length); },
  each(c, t) {
    tick(c, t);
    const round = Math.floor(t / ROUND), k = t % ROUND;
    const mine = list.slice(round * N, (round + 1) * N);
    const last = round * N >= list.length + (N - (list.length % N)) % N && !mine.length;
    const at = (i) => [(i % W) * STEP - 45, 0, Math.floor(i / W) * STEP - 28];
    const wipe = () => { for (let z = -56; z < 56; z += 28) c.run(`fill ${c.text([-80, -1, z])} ${c.text([-1, 1, z + 27])} air`, false), c.run(`fill ${c.text([0, -1, z])} ${c.text([79, 1, z + 27])} air`, false); };
    const put = (p, id) => attempt(() => c.block(p).setPermutation(BlockPermutation.resolve(id)));
    if (k === 0) { clean(c, 150); wipe(); c.cells = []; }
    if (last && round * N < list.length + 2 * N && !c.turned) {
      if (k === 1) TURNS.forEach((sides, i) => { const p = at(i * 2); c.set([p[0], -1, p[2]], 'stone'); for (const s of sides) if (s !== 'D') c.set(p.map((v, a) => v + DIR[s][a]), 'stone'); });
      if (k === 2) c.cells = TURNS.map((sides, i) => { const e = shulker(c, at(i * 2)); c.note('turn', [e.id, sides, t]); return e; });
      if (k === 6) TURNS.forEach((sides, i) => { const p = at(i * 2); if (!sides.includes('D')) c.set([p[0], -1, p[2]], 'air'); });
      if (k === 20) c.turned = true;
      return;
    }
    if (k === 1) mine.forEach(([how, id], i) => {
      const p = at(i);
      put([p[0], 0, p[2] - 1], 'minecraft:stone');
      if (how === 'over') put([p[0], -1, p[2]], 'minecraft:stone');
      put([p[0], how === 'under' ? -1 : 1, p[2]], id);
    });
    if (k === 2) mine.forEach(([how, id], i) => { const p = at(i); c.cells[i] = c.block([p[0], how === 'under' ? -1 : 1, p[2]])?.typeId === id ? shulker(c, p) : undefined; });
    if (k === 22) mine.forEach(([how, id], i) => {
      const e = c.cells[i], p = at(i);
      const now = attempt(() => c.block([p[0], how === 'under' ? -1 : 1, p[2]])?.typeId);
      c.note('case', [how, id.slice(10), e?.id ?? null, now === id, e?.isValid ? [e.location.x - c.origin.x - p[0] - 0.5, e.location.y - c.origin.y, e.location.z - c.origin.z - p[2] - 0.5].every((v) => Math.abs(v) < 0.1) : false]);
    });
  },
} };
