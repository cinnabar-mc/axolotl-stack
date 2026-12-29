# Tasks

## 1. Read

- [x] 1.1 A fixture: the record of a test account with a full inventory, armour, ender chest, effects and a bed, saved by BDS (`actors_world.py`)
- [ ] 1.2 Ask for the keys of a signed-in player's records (kinds and field names only); until then nothing is taken over with `online_mode`
- [x] 1.3 A reader for BDS's player record into `PlayerData`; a table in the code of every field: taken, left, not known
- [x] 1.4 The takeover at the join: matching, saving ours, setting BDS's aside, in that order
- [x] 1.5 Tests: once, a stop after each step, somebody else's self-signed id with `online_mode`, no rights, an unknown item, a damaged record
- [ ] 1.6 The two-way test with a full inventory: count every item in the world before and after (in a test from BDS's record: done; on running servers: open)

## 2. Write (after 1 is measured and this proposal is approved for it)

- [ ] 2.1 Write the record back, with the fields we do not know as they were read
- [ ] 2.2 The hash of what we wrote decides whose record is newer
- [ ] 2.3 The two-way test, twice there and back: every item once, pets with their owner

## 3. Docs

- [x] 3.1 Parity rows, `docs/quirks/bds.md`, README of the server: how to move a world
