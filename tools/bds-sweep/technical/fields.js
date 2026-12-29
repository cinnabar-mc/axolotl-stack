// Fields of blocks for the groups `event_queue*`: numbered places in one chunk of which no two touch, and what became of them.
const PER_ROW = 8;
const ROWS = 6;
// The i-th place; the chunk's rows with z of 12 and more stay free.
export const spot = (i) => [(i % PER_ROW) * 2, Math.floor(i / (PER_ROW * ROWS)) * 2, (Math.floor(i / PER_ROW) % ROWS) * 2];
export const range = (from, to) => Array.from({ length: to - from }, (_, i) => from + i);
// Numbers as text: `0-4 7`.
export const runs = (numbers) => {
  const parts = [];
  for (const n of [...numbers].sort((a, b) => a - b)) {
    const last = parts.at(-1);
    if (last && last[1] === n - 1) last[1] = n;
    else parts.push([n, n]);
  }
  return parts.map(([a, b]) => (a === b ? `${a}` : `${a}-${b}`)).join(' ');
};
export const place = (c, name, spots) => {
  for (const at of spots) c.run(`setblock ${c.text(at)} ${name}`);
};
// Notes which of `spots` stopped being `name` since the last tick. A chunk that is away says nothing.
// Not `numbered`: only how many.
export const watch = (c, label, name, spots, numbered = true) => {
  c.fields ??= {};
  const alive = (c.fields[label] ??= new Map(spots.map((at, i) => [i, at])));
  const left = [];
  for (const [i, at] of alive) {
    let block;
    try {
      block = c.block(at);
    } catch (error) {
      return;
    }
    if (!block) return;
    if (block.typeId !== `minecraft:${name}`) left.push(i);
  }
  if (left.length) c.note(label, numbered ? [left.length, runs(left)] : left.length);
  for (const i of left) alive.delete(i);
};
