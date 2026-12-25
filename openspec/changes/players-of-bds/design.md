# Design

## Decisions

### Who a record belongs to ([0162](../../../docs/decisions/0162-take-over-a-bds-players-record-once-by-a-proven-id.md))

| `online_mode` | The record has | Taken over by |
|---|---|---|
| on | an id of the account that the login proves (`MsaId`, to be confirmed) | that account |
| on | a self-signed id alone | nobody; the console says once that such a record is there |
| off | a self-signed id | the client that sends it, as on BDS |

### Once, although there are two databases

1. The player's first record of ours is saved with the `ServerId` it came from.
2. Then one write to the world moves BDS's record and its link to keys of ours (`unastar_taken_...`), byte for byte.

A stop between the two: the player has a record of ours, so nothing is taken over again, and step 2 is made up for at the next join.
Before step 2 is on disk no chest or ground of the world is saved with what the player brought: the join waits for both.

### Back and forth

- With part 1 alone: BDS finds no record and starts the player anew. What we set aside is kept, and our record stays the one that counts here.
- With part 2: we remember a hash of the record we wrote. If it still matches, ours is newer. If not, BDS had the player since: BDS's is
  taken over again and ours set aside. At no time do both count.

### What is taken over

`Inventory`, `Armor`, `Offhand`, `EnderChestInventory`, `PlayerUIItems`, `SelectedInventorySlot`, `Pos`, `Rotation`, `DimensionId`,
`Spawn*`, `PlayerLevel`, `PlayerLevelProgress`, `EnchantmentSeed`, `Attributes` (health, hunger, saturation, exhaustion, absorption),
`Air`, `ActiveEffects`, `recipe_unlocking`, `Tags`, `TimeSinceRest`, `HasSeenCredits`, the screens' layouts, `PlayerGameMode` (through the
house rules of the server) and `UniqueID`, by which scores and pets know their player.

Not taken over: `permissionsLevel`, `playerPermissionsLevel`, `abilities`.

An item this server does not know stops the takeover: the player joins with nothing taken, is told so, and the record stays whole.

## Risks

- The world is a file somebody may have made: stacks, enchantments, attributes and positions pass the same bounds as our own records.
- A record that cannot be read never refuses the join and is never changed.
