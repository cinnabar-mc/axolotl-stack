// Put into a world as a behaviour pack by `fight.py`: one player in the End, every dragon there read once a tick.
// Only BDS's public script API and commands.
import { system, world } from '@minecraft/server';
import { scene } from './scene.js';
import { shared } from './shared.js';

let lines = 0;
export const print = (row) => {
  const text = JSON.stringify(row);
  const size = 1500;
  const parts = Math.ceil(text.length / size);
  const id = ++lines;
  for (let i = 0; i < parts; i++) console.warn(`TECH ${id} ${i + 1}/${parts} ${text.slice(i * size, (i + 1) * size)}`);
};
export const attempt = (read) => { try { return read(); } catch { return undefined; } };
export const round = (n, by = 1e3) => Math.round(n * by) / by;
export const three = ({ x, y, z }) => [round(x), round(y), round(z)];
export let end;
export const run = (command) => attempt(() => end.runCommand(command)?.successCount);
export const say = (what, ...rest) => rows.push([system.currentTick, what, ...rest]);
export const player = () => world.getAllPlayers()[0];
export const order = (text) => run(`tellraw @a ${JSON.stringify({ rawtext: [{ text: `bds-sweep:${text} ;` }] })}`);
export const mark = (label) => { say('mark', label); order(`mark ${label}`); };
export const dragons = () => end.getEntities({ type: 'minecraft:ender_dragon' });
export const crystals = () => end.getEntities({ type: 'minecraft:ender_crystal' });
export const health = (one) => one.getComponent('minecraft:health');
export const stand = (x, y, z, look) => player().teleport({ x, y, z }, { dimension: end, ...(look ? { facingLocation: look } : {}) });
export const wait = function* (ticks) { for (let i = 0; i < ticks; i++) yield; };
const numbers = new Map();
export const number = (one) => {
  if (!numbers.has(one.id)) { numbers.set(one.id, numbers.size); say('new', numbers.size - 1, one.typeId.slice(10), three(one.location), one.id); }
  return numbers.get(one.id);
};
let rows = [];
export const view = { on: true, others: false };

world.afterEvents.entitySpawn.subscribe(({ entity }) => {
  if (!entity.isValid || !/dragon|crystal|cloud/.test(entity.typeId)) return;
  say('spawn', number(entity), entity.typeId.slice(10), three(entity.location), three(entity.getVelocity()));
});
world.afterEvents.entityRemove.subscribe(({ removedEntityId, typeId }) => {
  if (/dragon|crystal|cloud/.test(typeId)) say('gone', numbers.get(removedEntityId) ?? -1, typeId.slice(10));
});
world.afterEvents.entityHurt.subscribe(({ hurtEntity, damage, damageSource }) => {
  if (hurtEntity.isValid) say('hurt', hurtEntity.typeId.slice(10), number(hurtEntity), round(damage), damageSource.cause, damageSource.damagingEntity?.typeId ?? null);
});
world.afterEvents.explosion.subscribe(({ source, dimension }) => {
  if (dimension.id === 'minecraft:the_end') say('explosion', attempt(() => source?.typeId) ?? null, attempt(() => source && three(source.location)) ?? null);
});

function look() {
  if (!view.on) return;
  for (const one of dragons()) {
    if (!one.isValid) continue;
    say("d", number(one), ...[one.location.x, one.location.y, one.location.z, one.getRotation().y].map((n) => round(n, 1e5)), round(health(one).currentValue), attempt(() => one.target?.typeId.slice(10, 13)) ?? 0);
  }
  const who = player();
  if (who && system.currentTick % 5 === 0) say('p', ...three(who.location), round(health(who).currentValue), round(who.getRotation().y));
}

function* session() {
  const over = world.getDimension('overworld');
  const rule = (text) => attempt(() => over.runCommand(`gamerule ${text}`));
  for (const text of ['randomtickspeed 0', 'dodaylightcycle false', 'sendcommandfeedback false', 'commandblockoutput false',
    'naturalregeneration false', 'doimmediaterespawn true', `mobgriefing ${shared.griefing ?? true}`]) rule(text);
  while (!player()) yield;
  yield* wait(60);
  const who = player();
  order('loading-screen off');
  for (const effect of ['resistance', 'health_boost', 'fire_resistance', 'slow_falling']) who.addEffect(effect, 20000000, { amplifier: effect === 'slow_falling' ? 0 : 255, showParticles: false });
  who.setGameMode(shared.mode ?? 'Survival');
  who.teleport({ x: 0.5, y: 130, z: 30.5 }, { dimension: end });
  for (let i = 0; i < 600 && !(dragons().length && crystals().length >= 10); i++) {
    if (player()?.dimension.id === end.id && i % 20 === 0) stand(...(i % 80 < 40 ? [0.5, 130, 30.5] : [0.5, 130, -30.5]));
    yield;
  }
  say('area', run('tickingarea add -80 0 -80 79 0 79 middle true'));
  yield* wait(40);
  say('ready', dragons().length, crystals().map((one) => three(one.location)));
  rule('domobspawning false');
  run('kill @e[type=enderman]');
  yield* scene();
  say('end');
}

let work;
const timer = system.runInterval(() => {
  try {
    end ??= world.getDimension('the_end');
    look();
    work ??= session();
    if (work.next().done) {
      system.clearRun(timer);
      print({ rows });
      print({ done: true });
      return;
    }
    if (rows.length > 60) { print({ rows }); rows = []; }
  } catch (error) {
    print({ rows });
    print({ failed: `${error} ${error.stack ?? ''}` });
    system.clearRun(timer);
  }
}, 1);
