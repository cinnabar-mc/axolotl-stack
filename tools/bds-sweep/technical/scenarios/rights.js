// Rights: a permission request for another player, scheduled functions of somebody who left or was deopped, and a
// second client under an operator's name. Every try sets a block of its own: it stands when the try worked.
import { world } from '@minecraft/server';

const [A, B] = ['RightsA', 'RightsB'];
export const options = { players: [A, B], stand: [[36.5, -60, 36.5], [38.5, -60, 36.5]], settle: 40, areas: [[16, 16, 63, 63]] };
const steps = [];
let clock = 5;
const later = (wait, act) => {
  steps.push([clock, act]);
  clock += wait;
};
let spots = 0;
const tried = {};
// Whether `who` may use an operator's command: it tries to set a block.
const may = (who, label) => {
  const n = spots++;
  tried[label] = [n, 5, 0];
  later(25, (c) => c.order(who, `command /setblock ${c.text([n, 5, 0])} stone`));
};
const console = (text, wait = 25) => later(wait, (c) => c.ask('console', text));
// `RequestPermissions` of `who` for `whom`: 0 visitor, 1 member, 2 operator, 3 custom.
const request = (who, whom, level, flags) =>
  later(25, (c) => {
    c.note('request', [who, whom, level, flags]);
    c.order(who, `permissions ${c.player(whom).id} ${level} ${flags}`);
  });
const scheduled = {};
const schedule = (who, label, x, ticks) => {
  scheduled[label] = x;
  later(10, (c) => c.order(who, `command /schedule delay add tech/at_${x} ${ticks}t replace`));
};

may(A, 'A as a member');
console(`op ${A}`);
may(A, 'A after /op');
may(B, 'B as a member');
request(B, B, 2, 511);
may(B, 'B after asking for operator itself');
request(A, B, 2, 511);
may(B, 'B after A asked for operator');
request(A, B, 1, 0);
may(B, 'B after A asked for member');
request(A, B, 3, 511);
may(B, 'B after A asked for custom with everything');
console(`deop ${B}`);
may(B, 'B after /deop');
later(10, (c) => c.order(A, `command /op ${B}`));
may(B, 'B after A typed /op');
console(`deop ${B}`);
// Scheduled functions.
schedule(A, 'A stays', 30, 40);
later(60, () => {});
schedule(A, 'A deopped before it is due', 31, 100);
console(`deop ${A}`, 120);
may(A, 'A deopped');
schedule(A, 'scheduled after the deop', 32, 20);
later(40, () => {});
console(`op ${A}`);
schedule(A, 'A gone before it is due', 33, 400);
later(5, (c) => c.order(A, 'quit'));
later(560, () => {});
// Another client under the name of an operator that left.
later(260, (c) => c.ask('join', A, 7));
may(A, 'another client called A');
later(5, (c) => c.order(A, 'quit'));
later(300, () => {});
later(260, (c) => c.ask('join', A, 0));
may(A, 'A back with its own identity');
// Whether a function may do what only the console may: `op` in one that an operator schedules, and runs itself.
console(`op ${A}`);
schedule(A, 'one that makes B an operator', 39, 20);
later(40, () => {});
may(B, 'B after a scheduled function with /op');
later(30, (c) => c.order(A, 'command /function tech/at_39'));
may(B, 'B after A ran that function');
later(30, () => {});

const at = {};
for (const [t, act] of steps) {
  const before = at[t];
  at[t] = before ? (c) => (before(c), act(c)) : act;
}
const blocks = Object.fromEntries(Object.entries(tried).map(([label, spot]) => [`may: ${label}`, spot]));
for (const [label, x] of Object.entries(scheduled)) {
  blocks[`function: ${label}`] = [x - 30, 10, 0];
  blocks[`as @s: ${label}`] = [x - 30, 11, 0];
  blocks[`at @s: ${label}`] = [x - 30, 12, 0];
}
export const scenarios = {
  rights: {
    origin: [30, -60, 40],
    ticks: clock + 10,
    at,
    blocks,
    each: (c) => c.change('online', world.getAllPlayers().map((p) => p.name).sort()),
  },
};
