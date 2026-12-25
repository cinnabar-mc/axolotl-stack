// M2: what every actor is made of on BDS: all it says of its components through the script API a tick after /summon, and
// the first 40 ticks of its fall from 20 blocks up. Three of each kind: as it comes, by its birth event, and named.
import { shared } from './shared.js';

export const options = { spacing: 7, columns: 20, settle: 20, first: [8, 8], time: 'midnight' };
export const scenarios = {};
const UP = 20;
const round = (n) => (typeof n === 'number' && !Number.isInteger(n) ? Math.round(n * 1e5) / 1e5 : n);
// Every plain value of a component, and its lists of names.
const read = (component) => {
  const out = {};
  for (let proto = Object.getPrototypeOf(component); proto && proto !== Object.prototype; proto = Object.getPrototypeOf(proto))
    for (const name of Object.getOwnPropertyNames(proto)) {
      if (['constructor', 'entity', 'typeId', 'isValid'].includes(name)) continue;
      try {
        let value = component[name];
        if (typeof value === 'function') {
          if (!/^get(TypeFamilies|FeedItems|TameItems)$/.test(name)) continue;
          value = component[name]();
          value = value.map((one) => (typeof one === 'string' ? one : one.item ?? JSON.stringify(one)));
        }
        if (value === null || ['number', 'string', 'boolean'].includes(typeof value) || Array.isArray(value)) out[name] = Array.isArray(value) ? value : round(value);
      } catch (error) {
        // What a component cannot say now (a rider's mount, an empty item) is left out.
      }
    }
  return out;
};
for (const kind of shared.kinds)
  for (const [how, event, name] of [['plain', '', ''], ['born', 'minecraft:entity_born', ''], ['named', '', 'Census']])
    scenarios[`${kind}, ${how}`] = {
      ticks: 44,
      at: {
        2(c) {
          const { x, y, z } = c.at([0, UP, 0]);
          const at = `${x + 0.5} ${y} ${z + 0.5}`;
          c.run(name ? `summon ${kind} ${name} ${at}` : `summon ${kind} ${at}${event && ` 0 0 ${event}`}`);
          c.fall = [];
        },
        3(c) {
          const all = c.entities([[-3, UP - 6, -3], [3, UP + 6, 3]]);
          [c.one] = all.filter((e) => e.typeId.startsWith(`minecraft:${kind}`));
          c.note('came', all.map((e) => e.typeId.slice(10)).sort());
          if (!c.one) return;
          c.note('name', c.one.nameTag);
          const parts = {};
          for (const component of c.one.getComponents()) parts[component.typeId.replace('minecraft:', '')] = read(component);
          for (const part of Object.keys(parts).sort()) c.note(part, parts[part]);
          c.note('head', round(c.one.getHeadLocation().y - c.one.location.y));
        },
        42: (c) => c.note('fall', c.fall),
        43: (c) => c.one?.isValid && c.one.remove(),
      },
      each(c, t) {
        if (t < 2 || t > 42) return;
        c.fall.push(c.one?.isValid ? round(c.one.location.y - c.origin.y) : null);
      },
    };
