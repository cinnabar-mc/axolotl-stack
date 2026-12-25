# Station captures

What BDS 1.26.51 (Endstone 0.11.12, protocol 2193) answered a scripted gophertunnel client
at the stations: survival, operator, default superflat world, 2026-10-29 and 2026-10-30.
`../tests/replay.rs` runs every request through our engine and compares the answers.

A `.jsonl` file has one packet a line (`seq`, `dir`, `name`, `hex`: the packet with its header,
without the batch length) and only the packets the replay reads. The client-diff scenarios they
came from, with their steps, are in this repository's history at `8fa4416b6`
(`tools/client-diff/scenarios.json`).

| File | Scenario | Shows |
|---|---|---|
| `bds-anvil.jsonl` | `anvil` | renames, unit repairs, combining, enchantments from swords, the prior-work penalty |
| `bds-anvil-books.jsonl` | `anvil`, an earlier version with books (recording SHA-256 `17fbbb3c…`) | enchantments from books, and the NBT of five dropped results |
| `bds-anvil-wear.jsonl` | `anvil-wear` | 60 renames at one anvil, which breaks at the 12th |
| `bds-grindstone.jsonl` | `grindstone` | a disenchant and its four orbs |
| `bds-grindstone-combine.jsonl` | `grindstone`, a later run (`9203bf7c…`) | a disenchant, two swords made one, and the NBT of both results |
| `bds-grindstone-probe.jsonl` | `grindstone-probe` | the values of the action's recipe field that grind nothing |
| `bds-smithing.jsonl` | `smithing-table` (`e389ff6e…`) | a netherite upgrade and an armour trim, and the NBT of both results |
| `bds-enchanting.jsonl`, `bds-enchanting-seed2.jsonl` | `enchanting` | two players' offers for six items at 0, 15, 7 and 6 bookshelves, enchants, a refusal |
| `bds-enchanting-bookshelves.json` | `enchanting` | where that scenario set its bookshelves, and how many counted |
| `bds-stations.jsonl` | `stations-2` | stonecutter, loom and cartography-table crafts |
| `bds-enchanting-requests.json` | `enchanting` of `tools/bds-sweep` (`enchanting.py`) | per case the levels, lapis and offer costs, the status BDS answered and what was left: creative with and without lapis, a third offer that costs less than its position; `closed`: one session that left a sword in the table when the window closed; for later work, no test reads it yet |
| `bds-stations.jsonl` | `stations-2` | stonecutter, loom and cartography-table crafts (we do not replay the loom) |
| `bds-cartography.jsonl` | `cartography` | the map recipes as that client asked for them, all refused |
| `bds-grid-repair.jsonl` | `grid-repair` (`874ff389…`) | two pickaxes repaired in the crafting grid: the bonus combining adds |

The other runs of 2026-10-29 (a cursed item, a named item and a book at the grindstone; items left
in an anvil when it closes) were never committed, so what they showed counts as unverified.
