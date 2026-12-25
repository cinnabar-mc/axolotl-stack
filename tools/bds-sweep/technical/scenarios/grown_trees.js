// B5: trees out of a sapling, whole. Eight survival players bone-meal a ready sapling until it grows; every block of the tree
// is kept, by kind, as offsets from the sapling. The ground is grass on dirt, nothing else is near.
import { BlockVolume } from '@minecraft/server';
import { aim, click, give, options as eight, shifts, sweep, taken } from './clicks.js';
import { shared } from './shared.js';

export const options = { ...eight, rules: ['dotiledrops false', 'randomtickspeed 0'] };
const LENGTH = 40;
const AT = [0, 0, 3];
const LOW = [-9, -3, -6];
const HIGH = [9, 17, 12];
const scenes = shifts('trees', shared.trees, LENGTH, (c) => c.fill([LOW[0], -3, LOW[2]], [HIGH[0], -1, HIGH[2]], 'dirt'), (c, [n, sapling], k, player) => {
  if (k === 0) {
    sweep(c);
    c.fill([LOW[0], 0, LOW[2]], [HIGH[0], HIGH[1], HIGH[2]], 'air').fill([LOW[0], -2, LOW[2]], [HIGH[0], -2, HIGH[2]], 'dirt').fill([LOW[0], -1, LOW[2]], [HIGH[0], -1, HIGH[2]], 'grass_block');
    c.run(`setblock ${c.text(AT)} ${sapling}`, false);
    give(c, player, 'minecraft:bone_meal', 16);
    aim(c, player, { yaw: 0, pitch: 25 });
    c.clicks = 0;
    c.grown = false;
  }
  const kind = sapling.split(' ')[0];
  if (!c.grown && k > 2 && k % 3 === 0 && k < LENGTH - 4 && c.describe(AT).startsWith(kind)) {
    click(c, player, { on: AT, face: 1 });
    c.clicks++;
  }
  if (k !== LENGTH - 1) return;
  if (c.describe(AT).startsWith(kind)) return void c.note(`${kind} ${n}`, { clicks: c.clicks });
  const volume = new BlockVolume(c.at([LOW[0], 0, LOW[2]]), c.at(HIGH));
  const kinds = {};
  const put = (at) => {
    const cell = [at.x - c.origin.x, at.y - c.origin.y, at.z - c.origin.z];
    const text = c.describe(cell).replace(/\b(update_bit|persistent_bit|sapling_type|old_log_type|new_log_type)=\w+,?/g, '').replace(/,?\]$/, ']').replace('[]', '');
    (kinds[text] ??= []).push(cell.map((v, axis) => v - AT[axis]).join(' '));
  };
  for (const at of c.dimension.getBlocks(volume, { excludeTypes: ['minecraft:air'] }, true).getBlockLocationIterator()) put(at);
  // What of the ground is no grass any more.
  for (const at of c.dimension.getBlocks(new BlockVolume(c.at([LOW[0], -1, LOW[2]]), c.at([HIGH[0], -1, HIGH[2]])), { excludeTypes: ['minecraft:grass_block'] }, true).getBlockLocationIterator()) put(at);
  c.note(`${kind} ${n}`, { used: taken(c, player), blocks: kinds });
});
export const scenarios = scenes;
