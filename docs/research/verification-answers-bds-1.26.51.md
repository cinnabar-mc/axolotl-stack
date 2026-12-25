# What BDS 1.26.51 answered to the verification backlog

Answers to [verification-backlog.md](verification-backlog.md), session by session, measured black-box on plain BDS 1.26.51,
every session on two fresh worlds. "As ours" compares BDS's answer with our data or, where the code decides, with what the code
says when read; no test compares them yet, so no row is `verified` by this page. Contraptions, vehicles, villagers' trades and rights are in
[technical-bds-1.26.51.md](technical-bds-1.26.51.md).

## B1. Stack sizes

`/give @s <item> 65` to an empty inventory for each of the 1,660 items BDS gives (`tools/bds-sweep/technical.py run stack_sizes`), and
the slots afterwards. Both runs agree on all. Fixture: `crates/unastar-data/data/measured/stack_sizes.json`.

| | Items |
|---|---:|
| stack to 64 / 16 / 1 | 1,376 / 51 / 233 |
| as our item table (`crates/unastar-data/output/items.kdl`) | 1,656 |
| different | 4 |

| Item | BDS | Ours | Why |
|---|---|---|---|
| `minecraft:boat`, `minecraft:chest_boat`, `minecraft:shulker_box`, `minecraft:banner_pattern` | 1 | 64 | the name of an old group: BDS hands out `oak_boat`, `oak_chest_boat`, `white_shulker_box`, `creeper_banner_pattern`. The entry of the group itself is never in an inventory |

36 names give another item than they say (`gives_instead`: `dye` an ink sac, `log` an oak log, `monster_egg` an infested stone, ...).
`/give` of 65 items that do not stack fills all 36 slots with one each; where the other 29 go was not looked at.
