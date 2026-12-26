// Every event of the public script API a scenario may care about, as [tick, name, fields] of the arena it happened in.
import { world } from '@minecraft/server';
import { attempt, round, short } from './arena.js';

const spot = (block) => (arena) => arena.local(block);
const who = (entity) => (arena) => (entity ? arena.labels.get(entity.id) ?? attempt(() => arena.label(entity)) ?? 'gone' : undefined);
const source = (from) => ({ cause: from.cause, by: who(from.damagingEntity), with: who(from.damagingProjectile) });

// Event name to (event) => [the entity or place it belongs to, fields].
const AFTER = {
  entityHurt: (e) => [e.hurtEntity, { who: who(e.hurtEntity), damage: round(e.damage), ...source(e.damageSource) }],
  entityHealthChanged: (e) => [e.entity, { who: who(e.entity), from: round(e.oldValue), to: round(e.newValue) }],
  entityHeal: (e) => [e.healedEntity, { who: who(e.healedEntity), amount: round(e.healing), cause: e.healSource?.cause }],
  entityDie: (e) => [e.deadEntity, { who: who(e.deadEntity), ...source(e.damageSource) }],
  entitySpawn: (e) => [e.entity, { who: who(e.entity), cause: e.cause }],
  entityRemove: (e) => [{ id: e.removedEntityId }, { who: (arena) => arena.labels.get(e.removedEntityId) }],
  entityTamed: (e) => [e.entity, { who: who(e.entity), by: who(e.tamingEntity) }],
  entityHitEntity: (e) => [e.damagingEntity, { who: who(e.damagingEntity), hits: who(e.hitEntity) }],
  effectAdd: (e) => [e.entity, { who: who(e.entity), effect: short(e.effect.typeId), amplifier: e.effect.amplifier, duration: e.effect.duration }],
  dataDrivenEntityTrigger: (e) => [e.entity, { who: who(e.entity), event: e.eventId }],
  projectileHitEntity: (e) => [e.location, { who: who(e.projectile), hits: who(e.getEntityHit().entity), from: who(e.source) }],
  projectileHitBlock: (e) => [e.location, { who: who(e.projectile), block: spot(e.getBlockHit().block), from: who(e.source) }],
  explosion: (e) => [e.source ?? e.getImpactedBlocks()[0], { who: who(e.source), blocks: e.getImpactedBlocks().length }],
  playerInteractWithEntity: (e) => [e.player, { who: who(e.player), on: who(e.target), item: e.beforeItemStack && short(e.beforeItemStack.typeId), left: e.itemStack ? short(e.itemStack.typeId) : null }],
  playerInteractWithBlock: (e) => [e.player, { who: who(e.player), at: spot(e.block), block: short(e.block.typeId) }],
  playerPlaceBlock: (e) => [e.player, { who: who(e.player), at: spot(e.block), block: short(e.block.typeId) }],
  playerBreakBlock: (e) => [e.player, { who: who(e.player), at: spot(e.block), block: short(e.brokenBlockPermutation.type.id) }],
  itemStartUse: (e) => [e.source, { who: who(e.source), item: short(e.itemStack.typeId), left: e.useDuration }],
  itemReleaseUse: (e) => [e.source, { who: who(e.source), item: e.itemStack && short(e.itemStack.typeId), left: e.useDuration }],
  itemCompleteUse: (e) => [e.source, { who: who(e.source), item: short(e.itemStack.typeId) }],
  entityItemPickup: (e) => [e.entity, { who: who(e.entity), items: e.items.map((item) => `${short(item.typeId)}*${item.amount}`) }],
};
// Told before the health changes, also where no hurt follows. Its damage was that of the hurt in every hit seen so far.
const BEFORE = {
  entityHurt: (e) => [e.hurtEntity, { who: who(e.hurtEntity), damage: round(e.damage), ...source(e.damageSource) }],
};

// `arenas()` are those being played.
export const listen = (arenas) => {
  const hear = (table, signals, prefix) => {
    for (const [name, read] of Object.entries(table))
      signals[name].subscribe((event) => {
        const told = attempt(() => read(event));
        if (!told) return;
        const [owner, fields] = told;
        const place = owner && (attempt(() => owner.location) ?? owner);
        const arena = arenas().find((a) => (owner?.id && a.labels.has(owner.id)) || (place && a.holds(place)));
        if (!arena) return;
        const row = {};
        for (const [key, value] of Object.entries(fields)) {
          const shown = typeof value === 'function' ? value(arena) : value;
          if (shown !== undefined) row[key] = shown;
        }
        arena.events.push([arena.clock(), prefix + name, row]);
      });
  };
  hear(AFTER, world.afterEvents, '');
  hear(BEFORE, world.beforeEvents, 'before ');
};
