//! End-to-end mob tests through a real `GameServer`: spawning and the
//! AddActor wire form ([`spawn`]), the chicken and its egg ([`chicken`]),
//! the bat replayed against BDS sweeps ([`bat`]),
//! the creeper's fuse sensor replayed against BDS sweeps ([`creeper`]),
//! player interactions ([`interaction`]), leads and name tags replayed
//! against a BDS recording ([`leads`]), the other passive mobs
//! ([`passive`]), the zombie ([`zombie`]), the other hostile mobs
//! ([`hostile`]), door breaking ([`doors`]), what mobs hit past blocks
//! ([`sight`]), environment sensors and
//! timers ([`sensors`]), anger replayed against BDS captures ([`anger`]),
//! projectile actors replayed against BDS captures ([`projectiles`]), mobs
//! and players riding mobs ([`riding`]), the
//! silverfish replayed against BDS sweeps ([`silverfish`]), the polar bear
//! replayed against BDS sweeps ([`polar_bear`]), the slime and
//! magma cube replayed against BDS sweeps ([`slime`]), the enderman's
//! stare, teleports and carried blocks against BDS sweeps ([`enderman`],
//! [`enderman_places`]), the wither and the breeze ([`bosses`]), the ender
//! dragon ([`dragon`]), the creaking and its heart ([`creaking`]), the golems ([`golems`]), the blaze, the
//! ghast and their fireballs
//! ([`shooters`]), rain and lightning ([`storm`]),
//! air, climbing and the blocks that act on mobs ([`environment`]),
//! the rabbit ([`rabbit`]), the goat ([`goat`]), the armadillo
//! ([`armadillo`]), the fox ([`fox`]), panda ([`panda`]) and sniffer
//! ([`sniffer`]), the strider ([`strider`]), the armor stand
//! ([`armor_stand`]), the wolf and the rules of every pet
//! ([`pets`]), the cat and the ocelot ([`cats`]),
//! the raiders ([`raiders`]) and what each does alone: the witch against
//! BDS sweeps ([`witch`]), the vindicator and pillager ([`illagers`]) and
//! the evoker with its fangs ([`evoker`]), the shulker and its bullet
//! ([`shulkers`]), end crystals ([`crystals`]), the water mobs ([`aquatic`]),
//! the hoglin, piglin and piglin brute ([`nether`]), the bee and the phantom
//! ([`flyers`]), the allay ([`allay`]), the sculk blocks ([`sculk`]), the
//! warden ([`warden`]), the dolphin, axolotl, turtle and frog ([`shore`]) with
//! their eggs ([`eggs`]), the horse family ([`horses`]), what the camels and
//! llamas do ([`pack_animals`]), the villager ([`villager`]), trading with it
//! ([`trading`]) and its village ([`village_life`]), the wandering trader
//! ([`wanderer`]), pillager patrols ([`patrols`]), raids ([`raids`]), the
//! ravager ([`ravager`]), the guardians ([`guardian`]), the nautiluses ([`nautilus`]), the NPC ([`npc`]),
//! what mobs take and hold while it changes hands ([`items_kept`]), every mob against
//! the census of BDS ([`measured_census`]) and its saved records
//! ([`measured_records`]), what a hand does to them ([`measured_hands`]) and when they go
//! ([`measured_despawns`]), what pushes them ([`measured_pushes`]) and where they
//! breathe ([`measured_breath`], [`measured_smother`]), climb ([`measured_climbs`]) and are hurt
//! ([`measured_surroundings`]), how they stroll ([`measured_strolls`]) and look
//! ([`measured_looks`]), what they do to a player ([`measured_meetings`]) and to
//! another mob ([`measured_pairs`]), and how they swim ([`measured_swims`]), and
//! shared behaviour checked mob by mob for every spawnable mob that uses it
//! ([`facets`], [`spawnable_facets`], [`wild_facets`], [`shore_facets`],
//! [`pack_facets`], [`mob_facets`], [`shared_facets`], [`row_facets`]), and cushions
//! ([`cushions`]).

mod allay;
mod anger;
mod aquatic;
mod aquatic_facets;
mod armadillo;
mod armor_stand;
mod bat;
mod bds_mob;
mod bosses;
mod cats;
mod chicken;
mod copper_golem;
mod creaking;
mod creeper;
mod crystals;
mod cushions;
mod doors;
mod dragon;
mod drowned;
mod eggs;
mod enderman;
mod enderman_places;
mod environment;
mod evoker;
mod facets;
mod flyers;
mod fox;
mod goat;
mod golems;
mod guardian;
mod happy_ghast;
mod horses;
mod hostile;
mod illagers;
mod interaction;
mod items_kept;
mod leads;
mod loose;
mod measured_breath;
mod measured_census;
mod measured_climbs;
mod measured_despawns;
mod measured_gaps;
mod measured_hands;
mod measured_looks;
mod measured_meetings;
mod measured_pairs;
mod measured_pushes;
mod measured_records;
mod measured_smother;
mod measured_strolls;
mod measured_surroundings;
mod measured_swims;
mod measured_wilds;
mod mob_facets;
mod nautilus;
mod nether;
mod npc;
mod pack_animals;
mod pack_facets;
mod panda;
mod parrot;
mod passive;
mod patrols;
mod pets;
mod piston_ways;
mod polar_bear;
mod projectiles;
mod rabbit;
mod raiders;
mod raids;
mod ravager;
mod riding;
mod row_facets;
mod sculk;
mod sensors;
mod shared_facets;
mod shooters;
mod shore;
mod shore_facets;
mod shulkers;
mod sight;
mod silverfish;
mod slime;
mod sniffer;
mod spawn;
mod spawnable_facets;
mod spears;
mod spider;
mod storm;
mod strider;
mod sulfur_cube;
mod trading;
mod unread;
mod vehicles;
mod vex;
mod village_life;
mod village_walks;
mod villager;
mod wanderer;
mod warden;
mod wild_facets;
mod witch;
mod zombie;
