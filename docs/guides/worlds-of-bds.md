# Playing on in a world of BDS

unastar opens a world that BDS 1.26.51 made, and BDS opens it again afterwards. This page says how to move a world
and what happens to its players.

**Keep a copy of the world folder before you move it, each time.** Both servers write into the same files. A copy is
the only way back when something goes wrong.

## Moving a world here

1. Stop BDS. Copy its `worlds/<level-name>` folder to a safe place.
2. Put the folder into `worlds/` of unastar and set `server.level_name` to its name, or keep BDS's
   [`server.properties`](server-properties.md).
3. The world must be stored as LevelDB (`world.storage_provider`), which is the default.
4. Install the packs the world used ([packs](packs.md)) **before** players join. An item of a pack that is
   missing keeps a player's things from coming over (below).

## The players

A player gets what BDS had saved the first time they join: inventory, armour, ender chest, what lay on the
cursor and in the crafting grid, place, spawn point, experience, health, hunger, effects, recipes, tags, scores
and pets. This needs the player database (`players.leveldb_enabled`). It happens once. BDS's record is
then set aside inside the world, under a name BDS does not look at, unchanged.

- **Operators are not taken over.** Rights are in `permissions.json` alone.
- **With `online_mode` nobody's things come over yet.** BDS files a player without an account under a number the
  player's own game makes up, and anybody could send that number. How BDS files players who are signed in is not
  known yet. The log says so once for each such record.
- **Without `online_mode`** that number is what counts, as on BDS. Whoever sends it gets the things.
- **A player who has things here already** keeps those, and BDS's record stays where it is. To get
  BDS's instead, the player leaves with an empty inventory and an empty ender chest and joins again.
- **When a record cannot be read whole**, or has an item this server does not know, the log names the
  reason and the item. The player joins without it, and nothing is changed. Install the missing pack and let
  the player join again, empty-handed.

## Going back to BDS

The world itself goes back: blocks, containers, mobs, pets.

**The players do not go back yet.** A player who has joined here starts anew on BDS, with an empty inventory. What
they had stays in unastar's own `players` folder, and is theirs again when the world comes back here. What they
collect on BDS meanwhile does not come along, unless they had nothing here.

So before a world goes back to BDS for good, let everybody put their things, also those in the ender chest, into
ordinary chests. Those go along. Or go back to the copy.
