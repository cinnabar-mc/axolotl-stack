# Which random draws what in BDS's Nether and End

Found and not found while matching the saved chunks of seeds 0, 1 and 12345
(`docs/research/dimensions-bds-1.26.51.md`, Q23). Everything is black-box: a hypothesis builds blocks from the seed alone and
is counted against the saved ones. All randoms are the 32-bit Mersenne Twister. "Population seed" is the one of
`bedrock/decorate.rs`: chunk x and z times two odd numbers drawn from the world seed, summed, xor the seed.

## Found

| What | Random | Match |
|---|---|---|
| Nether terrain | world seed, 40 octaves | all but 9 to 16 blocks per 2.8 to 3.3 million |
| Nether biomes | world seed, and world seed + 1 | 98,289 of 98,304 columns |
| End terrain and islands | world seed, 40 octaves, then the island noise | 5 blocks of 939,000 |
| Chorus, small End islands | population seed, first draw unused | 2,402 of 2,402 and 1,401 of 1,401 blocks |
| Ancient debris | population seed, first draw unused | 2,827 of 3,306 blocks |
| Places of all structures | one random per grid cell | 212 of 212 |
| End city pieces | the cell's random, read on; rotation apart | 39,131 of 39,131 blocks |
| Attempts of the Nether's pack rules | the rule's own stream, from its first draw | huge fungi: 775 of 811 attempts over nylium grow; pillars: 14 of 14 first-ten attempts under a ceiling |
| Huge fungus, height and thickness | the rule's stream anew; a failed attempt takes two draws | 67 of 68 heights, 218 of 218 thick or not |
| Warped fungus, hat | the same, read on | 49 of 64 free-standing hats whole |
| Fossil, rotation and template | the rule's stream anew, first two draws | all 7 that stand |
| Bastion rotation and kind | the cell's random, third and fourth draw after the place (kind = 3 - draw) | four of four |
| Fortress pieces, spawners, chests, rubble | the cell's random, read on; the rubble's random is seeded with a draw shifted right by one | 147 of 147 pieces, 2 spawners, 3 chests, 18 of 18 end fillers |
| Loot seeds of the chests in fortresses, bastions and end cities | the chunk's population random from its first draw, shifted right by one; one draw per chest in piece order, two in end cities | 179 of 179; none of six ruined portals |
| A second fortress, at (64, 816), not used to find any of this | as above | 8 of 8 chests |
| Which chorus plant gives way | chunks in ascending x, then z | 2,402 of 2,402 blocks; in the other order 81 differ |

## Not found

- **Nether caves.** Test: every cave starts in open space. Over 768 chunks no hypothesis got above 31 % where chance gives
  27 %. Tried: about 120 mixes of chunk position and seed (pairs of the first four draws, raw, halved, odd; sum or xor; with
  the seed xored, added or not), Java's multipliers, the feature rule's own stream; the start at draws 0 to 8, six orders of x,
  y and z, three height ranges.
  Tried again on 2026-12-26 with whole tunnels, the test that solved the Overworld's (there a right recipe puts nearly every tunnel
  in open space): 63,360 recipes over the 404 chunks of the four Nether fixtures. Six mixes of position and seed, the skip roll
  before or after the count, count bounds 10, 15, 20 and 40, skip 2, 3, 4, 5 and 10, six orders, eleven height ranges, 0 to 3
  unused draws, the Overworld's walk of `112 - r(28)`. In the best one 14 of 42 tunnels are at least 90 % open, the median is 11 %.
- **Quartz, gold, magma, blackstone, gravel.** Not at a fixed place in the population stream (first 4,000 draws, three
  mixes), nor within 26 draws after the debris.
- **The patches in the forests' nylium** (8.9 % netherrack, about 10 blocks across, different in each world). Not one octave of
  improved or simplex noise at 0.025 to 0.2 per block correlates above 0.13, from the world seed (first 64 octaves), seeds
  near it, or 13 fixed seeds.
- **How BDS joins a bastion's pieces.** With Java's assembly on the cell's random the first pieces of all four stand where BDS
  has them, but the choices between variants (walls, stairs, stables) are right no more often than chance. Tried: ten shuffles, also
  read from the end; the connectors in file order and in 20 sorted ones; pools in reverse; the mob pieces, which BDS does not
  ship, present or absent; 230 seeds with up to 8 skipped draws and the cell's own with up to 40.
- **Hanging vines of the crimson hat.** A vine takes 3 draws and one per block. Its length is `1 + draw % 5` for 11 of 16; what
  the second and third draw do is open. Hats are BDS's up to there: 39 of 145 are whole.
- **The height of a fossil.** 35 rolls in 92 valley chunks, 7 fossils, on floors above and below the rule's height; no
  uniform start with a fall to the next floor gives which.
- **Twisting vines.** Attempts on a floor have clusters of 3 to 25 vines around them, Java's spread would mostly give 40 to 250.
  Only ten clean clusters.
- **How many basalt pillars a chunk tries.** 10 to 19, but not from the rule's stream.
- 479 debris blocks, mostly below y 32.
