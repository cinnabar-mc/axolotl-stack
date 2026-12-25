// Mobs that follow food (`minecraft:behavior.tempt`): two striders after a player with warped fungus, two cats after one with raw cod. Each player walks a
// square for 1,000 ticks and then stands for 900: what is heard is in the clients' captures (`tempt` sounds), where everybody is stands here.
const WHO = [['Fungus', 'warped_fungus', 'strider', [8.5, -60, 8.5]], ['Cod', 'cod', 'cat', [72.5, -60, 8.5]]];
export const options = { players: WHO.map(([name]) => name), stand: Object.fromEntries(WHO.map(([name, , , at]) => [name, [...at, 0, 0]])), settle: 40, areas: [] };
export const scenarios = {};
const SIDE = 50;
for (const [name, item, kind, [x, , z]] of WHO) {
  scenarios[kind] = {
    origin: [Math.floor(x), -60, Math.floor(z)],
    ticks: 2000,
    build(c) {
      c.run(`gamemode survival ${name}`);
      c.run(`replaceitem entity ${name} slot.hotbar 0 ${item} 1`);
      for (const at of [[3, 0, -3], [-3, 0, -3]]) c.summon(kind, at);
    },
    at: {
      20: (c) => (c.order(name, 'select 0'), c.all = c.entities([[-12, 0, -12], [12, 4, 12]]).filter((e) => e.typeId === `minecraft:${kind}`), c.note('mobs', c.all.map((e) => e.id))),
      60: (c) => (c.mark('walks'), c.order(name, 'move 0.5 0')),
      1060: (c) => (c.mark('stands'), c.order(name, 'move 0 0')),
      1990: (c) => c.mark('end'),
    },
    each(c, t) {
      if (t >= 60 && t < 1060 && (t - 60) % SIDE === 0) c.order(name, `look ${[0, 90, 180, -90][((t - 60) / SIDE) % 4]} 0`);
      if (t % 10 || !c.all) return;
      const place = (e) => (e?.isValid ? [e.location.x - c.origin.x, e.location.z - c.origin.z].map((v) => Math.round(v * 10) / 10) : 'gone');
      c.change('player', place(c.player(name)));
      c.all.forEach((e, n) => c.change(`${kind} ${n}`, place(e)));
    },
  };
}
