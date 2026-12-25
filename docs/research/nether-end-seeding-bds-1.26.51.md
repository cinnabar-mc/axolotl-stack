# Which random draws what in BDS's Nether and End

Found and not found while matching the saved chunks of seeds 0, 1 and 12345
(`docs/research/dimensions-bds-1.26.51.md`, Q23). Everything is black-box: a hypothesis builds blocks from the seed alone and
is counted against the saved ones. All randoms are the 32-bit Mersenne Twister. "Population seed" is the one of
`bedrock/decorate.rs`: chunk x and z times two odd numbers drawn from the world seed, summed, xor the seed.

## Found

| What | Random | Match |
|---|---|---|
| Nether terrain | world seed, 40 octaves | all but 9 to 15 blocks per 2.8 to 3.3 million |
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
| Bastion rotation | the cell's random, third draw after the place | four of four |

## Not found

- **Nether caves.** Test: every cave starts in open space. Over 768 chunks no hypothesis got above 31 % where chance gives
  27 %. Tried: about 120 mixes of chunk position and seed (pairs of the first four draws, raw, halved, odd; sum or xor; with
  the seed xored, added or not), Java's multipliers, the feature rule's own stream; the start at draws 0 to 8, six orders of x,
  y and z, three height ranges.
- **Quartz, gold, magma, blackstone, gravel.** Not at a fixed place in the population stream (first 4,000 draws, three
  mixes), nor within 26 draws after the debris.
- **The patches in the forests' nylium** (8.9 % netherrack, about 10 blocks across, different in each world). Not one octave of
  improved or simplex noise at 0.025 to 0.2 per block correlates above 0.13, from the world seed (first 64 octaves), seeds
  near it, or 13 fixed seeds.
- **The kind of a bastion.** No plain draw of 4 and no shuffle among the 14 draws after the place gives all four.
  With four samples, a draw that is different for all four turns up by chance once in ten tries, so the two seen say nothing.
- **Hanging vines of the crimson hat.** A vine takes 3 draws and one per block. Its length is `1 + draw % 5` for 11 of 16; what
  the second and third draw do is open. Hats are BDS's up to there: 39 of 145 are whole.
- **The height of a fossil.** 35 rolls in 92 valley chunks, 7 fossils, on floors above and below the rule's height; no
  uniform start with a fall to the next floor gives which.
- **Twisting vines.** Attempts on a floor have clusters of 3 to 25 vines around them, Java's spread would mostly give 40 to 250.
  Only ten clean clusters.
- **How many basalt pillars a chunk tries.** 10 to 19, but not from the rule's stream.
- 479 debris blocks, mostly below y 32.
