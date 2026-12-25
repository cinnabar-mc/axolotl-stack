# Design

## Decisions

### Who a record belongs to ([0162](../../../docs/decisions/0162-take-over-a-bds-players-record-once-by-a-proven-id.md))

| `online_mode` | The record has | Taken over by |
|---|---|---|
| on | an id of the account that the login proves (`MsaId`, to be confirmed) | that account |
| on | a self-signed id alone | nobody; the console says once that such a record is there |
| off | a self-signed id | the client that sends it, as on BDS |

### Once, although there are two databases

0. A mark in the world names the account that takes the record over.
1. The player's record of ours is saved with the `ServerId` of BDS's, which stays in it for good.
2. Then one write to the world moves BDS's record and its link to keys of ours (`unastar_taken_...`), byte for byte.

A stop between the two: the player's record names the one it came from, so nothing is taken over again, and step 2 is made up for at
the next join. Both writes are synced to the disk before the join goes on, or a power cut could undo the second alone.
Before step 2 is on disk no chest or ground of the world is saved with what the player brought: the join waits for both.

### Back and forth

- With part 1 alone: BDS finds no record and starts the player anew. What we set aside is kept. A record BDS makes then is another one:
  as long as the player has anything here, ours counts and BDS's stays where it is. Their things are not mixed, so nothing is there twice.
- With part 2: we remember a hash of the record we wrote. If it still matches, ours is newer. If not, BDS had the player since: BDS's is
  taken over again and ours set aside. At no time do both count.

### What is taken over

`Inventory`, `Armor`, `Offhand`, `EnderChestInventory`, `PlayerUIItems`, `SelectedInventorySlot`, `Pos`, `Rotation`, `DimensionId`,
`Spawn*`, `PlayerLevel`, `PlayerLevelProgress`, `EnchantmentSeed`, `Attributes` (health, hunger, saturation, exhaustion, absorption),
`Air`, `ActiveEffects`, `recipe_unlocking`, `Tags`, `TimeSinceRest`, `HasSeenCredits`, the screens' layouts, `PlayerGameMode` (through the
house rules of the server) and `UniqueID`, by which scores and pets know their player.

Not taken over: `permissionsLevel`, `playerPermissionsLevel`, `abilities`.

An item this server does not know stops the takeover: the player joins with nothing taken, the log names the item, and the record stays
whole. Such a player has a record of ours from then on. So that an owner can still mend it, a player who has nothing in any slot here gets
BDS's record at a later join; one who has something keeps that.

## Risks

- The world is a file somebody may have made: stacks, enchantments, attributes and positions pass the same bounds as our own records.
- A record that cannot be read never refuses the join and is never changed.
