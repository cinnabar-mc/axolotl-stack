//! What the players of the random play do, as plain text: [`generate`] turns a
//! seed into a [`List`] of steps, and a list is a file. Nothing here knows our
//! server, so that a client of BDS can play the same file. The lines, the
//! actions and what BDS's side needs for them are described in
//! `docs/research/item-conservation-audit.md`.
//!
//! The generator does not see what its steps lead to. It keeps in mind which
//! screen a player probably has open, and names what it wants by item, place or
//! mob name; whoever plays the list looks up where that is, and leaves a step
//! out that finds nothing.

use std::fmt;
use std::ops::Range;

/// The version of the file format.
const FORMAT: u32 = 1;
/// Who types the commands of the set-up: the server's console.
pub(super) const SERVER: &str = "server";
const NAMES: [&str; 3] = ["Player1", "Player2", "Player3"];
pub(super) const PLAYERS: usize = NAMES.len();

/// The floor's top; blocks, players and items are above it.
pub(super) const GROUND: i32 = 64;
/// The room inside the walls, on x and z.
pub(super) const INSIDE: Range<i32> = 1..15;
/// How high the walls go.
pub(super) const WALL: Range<i32> = GROUND..GROUND + 12;

/// One line of a list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Step {
    pub tick: u32,
    pub who: String,
    pub action: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct List {
    pub seed: u64,
    pub players: Vec<String>,
    /// In the order they are played.
    pub steps: Vec<Step>,
}

impl fmt::Display for List {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "format {FORMAT}")?;
        writeln!(f, "seed {}", self.seed)?;
        writeln!(f, "players {}", self.players.join(" "))?;
        for Step { tick, who, action } in &self.steps {
            writeln!(f, "{tick} {who} {action}")?;
        }
        Ok(())
    }
}

impl List {
    pub(super) fn parse(text: &str) -> Result<Self, String> {
        let mut list = Self {
            seed: 0,
            players: Vec::new(),
            steps: Vec::new(),
        };
        let mut version = None;
        for (number, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let wrong = |what: &str| format!("line {}, {what}: {line}", number + 1);
            let (first, rest) = line.split_once(' ').ok_or_else(|| wrong("one word"))?;
            match first {
                "format" => version = rest.parse::<u32>().ok(),
                "seed" => list.seed = rest.parse().map_err(|_| wrong("no number"))?,
                "players" => list.players = rest.split(' ').map(str::to_owned).collect(),
                _ => {
                    let tick = first.parse().map_err(|_| wrong("no tick"))?;
                    let (who, action) = rest.split_once(' ').ok_or_else(|| wrong("no action"))?;
                    if who != SERVER && !list.players.iter().any(|name| name == who) {
                        return Err(wrong("nobody of that name"));
                    }
                    if list.steps.last().is_some_and(|last| last.tick > tick) {
                        return Err(wrong("goes back in time"));
                    }
                    list.steps.push(Step {
                        tick,
                        who: who.to_owned(),
                        action: action.to_owned(),
                    });
                }
            }
        }
        if version != Some(FORMAT) {
            return Err(format!("not a list of format {FORMAT}"));
        }
        Ok(list)
    }
}

/// What a list is made for.
#[derive(Debug, Clone)]
pub(super) struct Shape {
    pub seed: u64,
    /// How many times players act.
    pub steps: u32,
    /// Ticks from one time to the next.
    pub pace: u32,
    /// How many steps a player that left stays away.
    pub away: Range<u32>,
    /// How many steps a player that joins does nothing.
    pub joining: u32,
    /// Whether what was saved is loaded again in the middle of it.
    pub reloads: bool,
}

impl Shape {
    /// As dense as it gets, for our server alone.
    pub(super) fn ours(seed: u64, steps: u32) -> Self {
        Self {
            seed,
            steps,
            pace: 1,
            away: 1..20,
            joining: 0,
            reloads: true,
        }
    }

    /// For our server and BDS. A client hears of a tick's changes before it acts
    /// again, and joins only once BDS has let its last session go (measured:
    /// about 10 seconds, and 6 between two logins from one address).
    pub(super) fn both(seed: u64) -> Self {
        Self {
            seed,
            steps: 400,
            pace: 4,
            away: 100..140,
            joining: 20,
            reloads: false,
        }
    }
}

/// SplitMix64: the same seed gives the same list whatever becomes of our
/// dependencies.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// A number in `0..n`.
    fn below(&mut self, n: u32) -> u32 {
        (self.next() % u64::from(n)) as u32
    }

    fn chance(&mut self, percent: u32) -> bool {
        self.below(100) < percent
    }

    fn pick<'a, T>(&mut self, of: &'a [T]) -> &'a T {
        &of[self.below(of.len() as u32) as usize]
    }
}

/// Slots of a screen beside the player's own: container, first slot, how many.
type Area = (&'static str, u8, u8);
type Window = &'static [Area];

const INVENTORY: Window = &[("grid", 28, 4)];
const CHEST: Window = &[("chest", 0, 27)];
const NINE: Window = &[("chest", 0, 9)];
const HOPPER: Window = &[("chest", 0, 5)];
const BARREL: Window = &[("barrel", 0, 27)];
const NONE: Window = &[];
/// Slots of screens, named while some other screen is open.
const ELSEWHERE: Window = &[
    ("chest", 0, 27),
    ("furnace-output", 2, 1),
    ("anvil", 1, 1),
    ("lapis", 15, 1),
    ("beacon", 27, 1),
    ("created", 50, 1),
];

/// A block the room is built with.
struct Fixture {
    pos: [i32; 3],
    block: &'static str,
    states: &'static str,
    /// The face that is clicked.
    face: u8,
    /// What a click on it opens.
    window: Window,
    /// What it takes from the hand.
    takes: &'static [&'static str],
}

const fn fixture(x: i32, y: i32, z: i32, block: &'static str, window: Window) -> Fixture {
    Fixture {
        pos: [x, GROUND + y, z],
        block,
        states: "",
        face: 1,
        window,
        takes: &[],
    }
}

impl Fixture {
    const fn states(self, states: &'static str) -> Self {
        Self { states, ..self }
    }

    const fn front(self, face: u8) -> Self {
        Self { face, ..self }
    }

    const fn takes(self, takes: &'static [&'static str]) -> Self {
        Self { takes, ..self }
    }
}

static FIXTURES: [Fixture; 29] = [
    // Copper golems sort what is in here into the chests.
    fixture(3, 0, 1, "copper_chest", CHEST),
    fixture(3, 0, 3, "chest", CHEST),
    fixture(3, 0, 6, "barrel", BARREL),
    fixture(
        3,
        0,
        9,
        "furnace",
        &[
            ("furnace-input", 0, 1),
            ("furnace-fuel", 1, 1),
            ("furnace-output", 2, 1),
        ],
    ),
    fixture(3, 0, 12, "anvil", &[("anvil", 1, 1), ("anvil-more", 2, 1)]),
    fixture(6, 0, 3, "undyed_shulker_box", &[("shulker", 0, 27)]),
    fixture(
        6,
        0,
        6,
        "grindstone",
        &[("grindstone", 16, 1), ("grindstone-more", 17, 1)],
    ),
    fixture(6, 0, 9, "crafting_table", &[("grid", 32, 9)]),
    fixture(6, 0, 12, "frame", NONE)
        .states(r#"["facing_direction"=1]"#)
        .takes(&["diamond_sword", "gold_ingot", "potion"]),
    // A chest over a hopper over a barrel.
    fixture(9, 0, 3, "barrel", BARREL),
    fixture(9, 1, 3, "hopper", HOPPER).states(r#"["facing_direction"=0]"#),
    fixture(9, 2, 3, "chest", CHEST),
    fixture(
        9,
        0,
        6,
        "enchanting_table",
        &[("enchanting", 14, 1), ("lapis", 15, 1)],
    ),
    fixture(9, 0, 9, "lectern", NONE).takes(&["writable_book"]),
    fixture(9, 0, 12, "jukebox", NONE).takes(&["music_disc_cat"]),
    fixture(12, 0, 3, "ender_chest", CHEST),
    fixture(13, 0, 4, "flower_pot", NONE).takes(&["dandelion"]),
    // A dropper into a chest, and a dispenser into the open.
    fixture(12, 0, 6, "dropper", NINE).states(r#"["facing_direction"=5]"#),
    fixture(13, 0, 6, "chest", CHEST),
    fixture(12, 0, 9, "dispenser", NINE).states(r#"["facing_direction"=4]"#),
    // A piston lifts a barrel and lets it down.
    fixture(9, 0, 14, "sticky_piston", NONE).states(r#"["facing_direction"=1]"#),
    fixture(9, 1, 14, "barrel", BARREL),
    // On the pyramid in the floor ([`PYRAMID`]).
    fixture(10, 0, 11, "beacon", &[("beacon", 27, 1)]),
    fixture(12, 0, 12, "soul_campfire", NONE).takes(&["potato"]),
    fixture(13, 0, 1, HIVE, NONE)
        .states(r#"["honey_level"=5]"#)
        .takes(&["glass_bottle", "shears"]),
    // Now and then under power, when it swaps with the hotbar.
    fixture(6, 0, 1, "oak_shelf", NONE)
        .states(r#"["minecraft:cardinal_direction"="south"]"#)
        .front(3)
        .takes(&["gold_ingot", "potato", "bundle", "diamond_sword"]),
    fixture(3, 0, 14, "chiseled_bookshelf", NONE)
        .states(r#"["direction"=2]"#)
        .front(2)
        .takes(&["writable_book"]),
    fixture(6, 0, 14, "decorated_pot", NONE).takes(&["gold_ingot", "potato", "bundle"]),
    fixture(12, 0, 14, "suspicious_gravel", NONE).takes(&["brush"]),
];

const HIVE: &str = "beehive";
/// The corners of the layer under the beacon, of a block no blast breaks.
const PYRAMID: [[i32; 3]; 2] = [[9, GROUND - 1, 10], [11, GROUND - 1, 12]];
/// Where power reaches the dropper, the dispenser, the piston and the shelf.
const POWER: [[i32; 3]; 4] = [
    [12, GROUND + 1, 6],
    [12, GROUND + 1, 9],
    [10, GROUND, 14],
    [6, GROUND + 1, 1],
];

/// A mob or vehicle the room is kept with, by its name tag.
struct Beast {
    name: &'static str,
    identifier: &'static str,
    /// The spawn event it is summoned with, if not its own.
    event: &'static str,
    takes: &'static [&'static str],
    /// What clicking it, or opening the inventory on its back, shows.
    window: Window,
    rides: bool,
}

const fn beast(
    name: &'static str,
    identifier: &'static str,
    takes: &'static [&'static str],
) -> Beast {
    Beast {
        name,
        identifier,
        event: "",
        takes,
        window: NONE,
        rides: false,
    }
}

const PIGLIN: &str = "piglin";
/// A wandering trader, which brings its own llamas. They have no name tags:
/// [`LED`] before a name is the nearest mob on the lead of the one so called.
const WANDERER: &str = "wanderer";
pub(super) const LED: &str = "led:";
/// The llamas a trader brought.
const BROUGHT: &str = "type=trader_llama,name=!traderllama";
const TRADER: &str = "farmer";
/// Mobs of [`BEASTS`] every server here has long known.
const COMMON: usize = 4;

/// The last ones came with villager trading, mounts' chests, vehicles that carry
/// items and mobs in buckets. A server without one refuses its summon, and the
/// steps for it find nobody.
static BEASTS: [Beast; 17] = [
    beast("pig", "pig", &["saddle", "potato", "lead"]),
    beast("cow", "cow", &["bucket", "lead"]),
    beast("sheep", "sheep", &["shears", "lead"]),
    beast(PIGLIN, "piglin", &["gold_ingot"]),
    Beast {
        event: "minecraft:become_farmer",
        ..beast(TRADER, "villager", &[])
    },
    Beast {
        event: "minecraft:spawn_tame_adult",
        window: &[("chest", 1, 16)],
        rides: true,
        ..beast("donkey", "donkey", &["chest", "saddle"])
    },
    Beast {
        window: CHEST,
        rides: true,
        ..beast("chestboat", "chest_boat", &[])
    },
    Beast {
        window: HOPPER,
        ..beast("hoppercart", "hopper_minecart", &[])
    },
    beast("axolotl", "axolotl", &["water_bucket"]),
    // These take what they are given or find, and hand it on or drop it.
    beast("allay", "allay", &["gold_ingot", "dandelion"]),
    beast("fox", "fox", &["lead"]),
    beast("coppergolem", "copper_golem", &["shears"]),
    // What it wears and holds falls when it breaks.
    beast(
        "armorstand",
        "armor_stand",
        &["diamond_sword", "gold_ingot", "bundle"],
    ),
    Beast {
        event: "minecraft:spawn_tame_adult",
        window: &[("chest", 1, 15)],
        rides: true,
        ..beast("llama", "llama", &["chest", "lead"])
    },
    Beast {
        event: "minecraft:on_tame",
        window: &[("chest", 1, 15)],
        rides: true,
        ..beast("traderllama", "trader_llama", &["chest", "lead"])
    },
    Beast {
        event: "minecraft:scheduled",
        ..beast(WANDERER, "wandering_trader", &[])
    },
    Beast {
        window: &[("chest", 1, 15)],
        rides: true,
        ..beast("led:wanderer", "trader_llama", &["chest", "lead"])
    },
];

/// What players are given: item, how many, data value.
static SUPPLIES: [(&str, u8, u8); 33] = [
    ("oak_log", 8, 0),
    ("oak_planks", 16, 0),
    ("stick", 8, 0),
    ("chest", 2, 0),
    ("gold_ingot", 12, 0),
    ("gold_block", 2, 0),
    ("gold_nugget", 20, 0),
    ("raw_gold", 5, 0),
    ("bucket", 2, 0),
    ("water_bucket", 1, 0),
    ("potato", 32, 0),
    ("bread", 8, 0),
    ("sand", 12, 0),
    ("saddle", 1, 0),
    ("lead", 4, 0),
    ("shears", 1, 0),
    ("music_disc_cat", 1, 0),
    ("writable_book", 1, 0),
    ("frame", 2, 0),
    ("dandelion", 3, 0),
    ("undyed_shulker_box", 1, 0),
    ("bundle", 2, 0),
    ("brush", 1, 0),
    ("red_dye", 4, 0),
    ("diamond_sword", 1, 0),
    ("trident", 1, 0),
    ("bow", 1, 0),
    ("arrow", 8, 0),
    ("painting", 1, 0),
    ("lapis_lazuli", 16, 0),
    ("glass_bottle", 2, 0),
    ("emerald", 8, 0),
    // Strong harming, which kills who is hurt.
    ("potion", 1, 24),
];

/// The bundles a screen shows, as a request names them.
const BUNDLES: [&str; 3] = ["bundle", "bundle2", "bundle3"];

/// What is put on the floor.
const PLACED: [&str; 8] = [
    "chest",
    "oak_planks",
    "gold_block",
    "sand",
    "undyed_shulker_box",
    "water_bucket",
    "bucket",
    "axolotl_bucket",
];
const MEALS: [&str; 3] = ["bread", "potato", "potion"];
/// Ticks a meal takes.
const MEAL_TICKS: u32 = 32;
/// Ticks a trident or bow is drawn, and a few to spare.
const DRAW_TICKS: u32 = 14;

/// A grid recipe of one ingredient that keeps its worth.
struct Recipe {
    id: &'static str,
    ingredient: &'static str,
    cells: u8,
    makes: u8,
}

const fn recipe(id: &'static str, ingredient: &'static str, cells: u8, makes: u8) -> Recipe {
    Recipe {
        id,
        ingredient,
        cells,
        makes,
    }
}

static RECIPES: [Recipe; 5] = [
    recipe("oak_planks", "oak_log", 1, 4),
    recipe("gold_nugget", "gold_ingot", 1, 9),
    recipe("gold_ingot_from_block", "gold_block", 1, 9),
    recipe("gold_block", "gold_ingot", 9, 1),
    recipe("gold_ingot_from_nuggets", "gold_nugget", 9, 1),
];

/// Dyes a shulker box or a bundle with whatever it holds: recipe and item.
static DYES: [(&str, &str); 2] = [
    ("shulkerBox_shulker_box_color_dye_1_0", "undyed_shulker_box"),
    ("bundle_dye_1", "bundle"),
];

/// Steps from one round of putting back what the play used up to the next.
const ROUND: u32 = 40;
/// Rounds after which players and floor are emptied and start over.
const FRESH: u32 = 10;
/// A piglin turns undead after 300 ticks in the overworld.
const PIGLIN_TICKS: u32 = 120;

/// The list of `shape`: the set-up, the play, and a calm end in which everybody
/// is there, alive and has no screen open.
pub(super) fn generate(shape: &Shape) -> List {
    let mut writer = Writer {
        shape,
        rng: Rng(shape.seed),
        step: 0,
        tick: 0,
        piglin: 0,
        joins: Vec::new(),
        moves: Vec::new(),
        acts: Vec::new(),
        later: Vec::new(),
        players: NAMES.map(|_| Player {
            away: false,
            busy: 0,
            window: NONE,
        }),
        steps: Vec::new(),
    };
    writer.build();
    for step in 0..shape.steps {
        if step.is_multiple_of(ROUND) {
            writer.restock(step / ROUND);
        }
        writer.play();
    }
    writer.calm_down();
    List {
        seed: shape.seed,
        players: NAMES.map(str::to_owned).to_vec(),
        steps: writer.steps,
    }
}

struct Player {
    away: bool,
    /// The step until which it starts nothing new: it eats, which whoever does
    /// something else meanwhile never finishes, or it is still joining.
    busy: u32,
    /// What the screen it probably has open shows beside its own slots; empty
    /// without a screen.
    window: Window,
}

/// Something decided on before its time.
struct Later {
    step: u32,
    who: usize,
    near: Option<String>,
    action: String,
}

struct Writer<'a> {
    shape: &'a Shape,
    rng: Rng,
    step: u32,
    tick: u32,
    /// When the piglin was last a new one.
    piglin: u32,
    /// This step's lines: first who joins, then where players go, then what they
    /// do.
    joins: Vec<usize>,
    moves: Vec<(usize, String)>,
    acts: Vec<(usize, String)>,
    later: Vec<Later>,
    players: [Player; PLAYERS],
    steps: Vec<Step>,
}

fn block([x, y, z]: [i32; 3]) -> String {
    format!("{x} {y} {z}")
}

/// Where somebody stands in `cell`.
fn feet([x, y, z]: [i32; 3]) -> String {
    format!("{x}.5 {y} {z}.5")
}

fn all_of(range: &Range<i32>) -> (i32, i32) {
    (range.start, range.end - 1)
}

impl Writer<'_> {
    fn line(&mut self, tick: u32, who: &str, action: String) {
        self.steps.push(Step {
            tick,
            who: who.to_owned(),
            action,
        });
    }

    /// A command of the set-up. Its tick has nothing else in it.
    fn server(&mut self, command: impl Into<String>) {
        self.line(self.tick, SERVER, command.into());
    }

    /// `who` does `action` in this step, standing `near` something if it matters.
    /// Who does two things in a step does them from one place.
    fn act(&mut self, who: usize, near: Option<String>, action: impl Into<String>) {
        if let Some(near) = near
            && !self.moves.iter().any(|(mover, _)| *mover == who)
        {
            let go = format!("run /tp {} {near}", NAMES[who]);
            self.moves.push((who, go));
        }
        self.acts.push((who, action.into()));
    }

    fn later(&mut self, steps: u32, who: usize, near: Option<String>, action: impl Into<String>) {
        self.later.push(Later {
            step: self.step + steps,
            who,
            near,
            action: action.into(),
        });
    }

    /// The room and its rules.
    fn build(&mut self) {
        let ((low, high), (floor, top)) = (all_of(&INSIDE), all_of(&WALL));
        let (first, last, under) = (low - 1, high + 1, floor - 1);
        self.server(format!(
            "/tickingarea add {first} {under} {first} {last} {top} {last} room true"
        ));
        for rule in [
            "domobspawning false",
            "dodaylightcycle false",
            "doweathercycle false",
            "dofiretick false",
            "randomtickspeed 0",
        ] {
            self.server(format!("/gamerule {rule}"));
        }
        self.server("/difficulty easy");
        self.server("/time set noon");
        self.server("/weather clear");
        self.tick += 40;
        for (from, to) in [
            ([first, under, first], [last, under, last]),
            ([first, floor, first], [last, top, first]),
            ([first, floor, last], [last, top, last]),
            ([first, floor, first], [first, top, last]),
            ([last, floor, first], [last, top, last]),
        ] {
            self.server(format!("/fill {} {} bedrock", block(from), block(to)));
        }
        // What flies would leave over the walls, and come back below the floor.
        let [from, to] = [[first, top + 1, first], [last, top + 1, last]].map(block);
        self.server(format!("/fill {from} {to} barrier"));
        let [from, to] = PYRAMID.map(block);
        self.server(format!("/fill {from} {to} netherite_block"));
        self.tick += 1;
        for name in NAMES {
            self.server(format!("/spawnpoint {name} 7 {GROUND} 7"));
            self.server(format!("/tp {name} {}", feet([7, GROUND, 7])));
        }
        self.tick += 20;
    }

    /// Put back the blocks, mobs and items the play used up.
    fn restock(&mut self, round: u32) {
        let (low, high) = all_of(&INSIDE);
        let room = format!("{low} {GROUND} {low} {high} {} {high}", GROUND + 3);
        for gone in ["water", "flowing_water", "redstone_block", "gravel"] {
            self.server(format!("/fill {room} air replace {gone}"));
        }
        for fixture in &FIXTURES {
            // A hive is filled again, the others stay as they are.
            let keep = if fixture.block == HIVE { "" } else { " keep" };
            let states = match fixture.states {
                "" => String::new(),
                states => format!(" {states}"),
            };
            let at = block(fixture.pos);
            self.server(format!("/setblock {at} {}{states}{keep}", fixture.block));
        }
        let fresh = round.is_multiple_of(FRESH);
        if self.tick - self.piglin >= PIGLIN_TICKS {
            self.piglin = self.tick;
            self.server(format!("/kill @e[name={PIGLIN}]"));
            self.server("/kill @e[type=zombie_pigman]");
            if fresh {
                self.server("/kill @e[type=wandering_trader]");
                self.server(format!("/kill @e[{BROUGHT}]"));
            }
            // Until the dead are gone and a new one can come.
            self.tick += 25;
        }
        if fresh {
            self.server("/clear @a");
            self.server("/kill @e[type=item]");
        }
        // Once each: a second time would let it take a second chest.
        let new = format!("@e[{BROUGHT},tag=!tame]");
        self.server(format!("/event entity {new} minecraft:on_tame"));
        self.server(format!("/tag {new} add tame"));
        for beast in BEASTS.iter().filter(|beast| !beast.name.starts_with(LED)) {
            // Off the walls: a boat or a donkey is wider than a cell, and what
            // is put half into a wall is not held by it.
            let [x, y, z] = self.floor();
            let (low, high) = (low + 1, high - 1);
            let at = feet([x.clamp(low, high), y, z.clamp(low, high)]);
            let (name, identifier) = (beast.name, beast.identifier);
            let summon = match beast.event {
                "" => format!("summon {identifier} {name} {at}"),
                event => format!("summon {identifier} {at} 0 0 {event} {name}"),
            };
            self.server(format!(
                "/execute unless entity @e[name={name}] run {summon}"
            ));
        }
        if self.shape.reloads {
            self.store_commands();
        }
        self.server("/effect @a instant_health 1 10 true");
        self.server("/effect @a hunger 2 100 true");
        self.server("/xp 30L @a");
        for (who, name) in NAMES.iter().enumerate() {
            if self.players[who].away {
                continue;
            }
            let given: Vec<_> = if fresh {
                SUPPLIES.iter().collect()
            } else {
                (0..4).map(|_| self.rng.pick(&SUPPLIES)).collect()
            };
            for (item, count, data) in given {
                self.server(format!("/give {name} {item} {count} {data}"));
            }
        }
        self.tick += self.shape.pace;
    }

    /// Command blocks under the roof that run every few ticks until the next round, in
    /// the middle of the chunk's turn: they move who and what is there, and change blocks
    /// that nobody counts: bedrock, which nothing breaks, where there was air. None makes
    /// or takes an item. Only for our server: BDS sets no
    /// command by a command.
    fn store_commands(&mut self) {
        let (low, high) = all_of(&INSIDE);
        let roof = GROUND + 9;
        for x in [low, low + 1, low + 2] {
            let name = *self.rng.pick(&NAMES);
            let to = feet(self.floor());
            let [free, far] = [[low, roof - 2, low], [high, roof - 2, high]].map(block);
            let command = match self.rng.below(7) {
                0 => format!("tp {name} {to}"),
                1 => format!("tp @e[type=item,c=2] {to}"),
                2 => format!("tp @e[type=chest_minecart,c=1] {to}"),
                3 => format!("fill {free} {far} bedrock keep"),
                4 => format!("fill {free} {far} air replace bedrock"),
                5 => format!(
                    "execute as {name} at @s run setblock ~ {} ~ bedrock keep",
                    roof - 2
                ),
                _ => "effect @a speed 1 1 true".to_owned(),
            };
            self.server(format!("stored {} {command}", block([x, roof, low])));
        }
    }

    /// One step: one to six things at once, half of the time all at one block.
    fn play(&mut self) {
        self.due();
        let focus = self.rng.chance(50).then(|| self.rng.pick(&FIXTURES));
        for _ in 0..=self.rng.below(6) {
            let who = self.rng.below(PLAYERS as u32) as usize;
            let fixture = focus.unwrap_or_else(|| self.rng.pick(&FIXTURES));
            let player = &self.players[who];
            if !player.away && player.busy <= self.step {
                self.choose(who, fixture);
            }
        }
        self.end_step();
    }

    /// What was put off until this step.
    fn due(&mut self) {
        let step = self.step;
        let (due, later): (Vec<_>, Vec<_>) = std::mem::take(&mut self.later)
            .into_iter()
            .partition(|later| later.step <= step);
        self.later = later;
        for Later {
            who, near, action, ..
        } in due
        {
            if action == "join" {
                self.joins.push(who);
                self.players[who].away = false;
                self.players[who].busy = step + self.shape.joining;
            } else if !self.players[who].away {
                self.act(who, near, action);
            }
        }
    }

    fn end_step(&mut self) {
        // A tick ahead, if there is one between two steps.
        let early = self.tick - (self.shape.pace - 1).min(1);
        for who in std::mem::take(&mut self.joins) {
            self.line(early, NAMES[who], "join".to_owned());
        }
        for (who, action) in std::mem::take(&mut self.moves) {
            self.line(early, NAMES[who], action);
        }
        for (who, action) in std::mem::take(&mut self.acts) {
            self.line(self.tick, NAMES[who], action);
        }
        self.step += 1;
        self.tick += self.shape.pace;
    }

    fn calm_down(&mut self) {
        while !self.later.is_empty() {
            self.due();
            self.end_step();
        }
        for action in ["respawn", "close"] {
            for who in 0..PLAYERS {
                self.act(who, None, action);
            }
            self.end_step();
        }
        self.tick += 40;
        self.server("settle");
    }

    fn floor(&mut self) -> [i32; 3] {
        let (low, high) = all_of(&INSIDE);
        let mut along = || low + self.rng.below((high - low + 1) as u32) as i32;
        [along(), GROUND, along()]
    }

    /// A cell on the floor diagonal to `pos`, from where its block is in reach.
    fn beside(&mut self, [x, _, z]: [i32; 3]) -> String {
        let (low, high) = all_of(&INSIDE);
        let mut next_to = |value: i32| {
            let step = if self.rng.chance(50) { 1 } else { -1 };
            (value + step).clamp(low, high)
        };
        feet([next_to(x), GROUND, next_to(z)])
    }

    fn choose(&mut self, who: usize, fixture: &'static Fixture) {
        match self.rng.below(100) {
            0..30 => self.rearrange(who),
            30..42 => self.craft(who),
            42..55 => self.click(who, fixture),
            55..60 => self.close(who),
            60..66 => {
                let slot = self.rng.below(9);
                self.act(who, None, format!("select {slot}"));
            }
            66..77 => self.touch(who),
            77..82 => self.use_in_air(who),
            82..85 => {
                let near = self.beside(fixture.pos);
                self.act(who, Some(near), format!("hit {}", block(fixture.pos)));
            }
            85..88 => {
                let floor = self.floor();
                let pos = if self.rng.chance(40) {
                    fixture.pos
                } else {
                    floor
                };
                let near = self.beside(pos);
                self.act(who, Some(near), format!("break {}", block(pos)));
            }
            88..91 => self.power(who),
            91 => {
                let at = self.beside(fixture.pos);
                self.act(who, None, format!("run /summon tnt {at}"));
            }
            92 => {
                self.act(who, None, format!("run /kill {}", NAMES[who]));
                self.players[who].window = NONE;
                let dead = 2 + self.rng.below(9);
                self.later(dead, who, None, "respawn");
            }
            // One at a time: it takes two to want the same thing.
            93 if self.players.iter().all(|player| !player.away) => {
                self.act(who, None, "leave");
                self.players[who] = Player {
                    away: true,
                    busy: 0,
                    window: NONE,
                };
                let Range { start, end } = self.shape.away;
                let away = start + self.rng.below(end - start);
                self.later(away, who, None, "join");
            }
            94 if self.shape.reloads => self.act(who, None, "reload"),
            94..96 => self.open(who),
            96..98 => self.act(who, None, "respawn"),
            _ => {
                let at = feet(self.floor());
                self.act(who, None, format!("run /tp {} {at}", NAMES[who]));
            }
        }
    }

    fn open(&mut self, who: usize) {
        self.act(who, None, "open");
        self.players[who].window = INVENTORY;
    }

    fn close(&mut self, who: usize) {
        self.act(who, None, "close");
        self.players[who].window = NONE;
    }

    /// Items move only while a screen is open; now and then it is tried without.
    fn see_to_a_screen(&mut self, who: usize) {
        if self.players[who].window.is_empty() && self.rng.chance(95) {
            self.open(who);
        }
    }

    /// Take one of `items` in hand, then do `action`, sometimes twice at once.
    fn with(
        &mut self,
        who: usize,
        items: &[&'static str],
        near: Option<String>,
        action: impl Into<String>,
    ) {
        let (item, slot) = (*self.rng.pick(items), self.rng.below(9));
        self.see_to_a_screen(who);
        let swap = format!("request swap first:minecraft:{item} inv:{slot}");
        self.act(who, None, swap);
        self.act(who, None, format!("select {slot}"));
        self.close(who);
        let action = action.into();
        self.later(1, who, near, action.clone());
        if self.rng.chance(20) {
            self.later(1, who, None, action);
        }
    }

    /// Click a fixture, or put something on the floor.
    fn click(&mut self, who: usize, fixture: &'static Fixture) {
        if self.rng.chance(30) {
            let cell @ [x, y, z] = self.floor();
            let near = self.beside(cell);
            let click = format!("click {} 1", block([x, y - 1, z]));
            return self.with(who, &PLACED, Some(near), click);
        }
        let near = self.beside(fixture.pos);
        let click = format!("click {} {}", block(fixture.pos), fixture.face);
        if !fixture.takes.is_empty() && self.rng.chance(70) {
            return self.with(who, fixture.takes, Some(near), click);
        }
        self.act(who, Some(near), click);
        self.players[who].window = fixture.window;
    }

    /// Use or hit a mob, or get at what it carries or sells.
    fn touch(&mut self, who: usize) {
        let beast = if self.rng.chance(65) {
            self.rng.pick(&BEASTS[..COMMON])
        } else {
            self.rng.pick(&BEASTS[COMMON..])
        };
        let name = beast.name;
        let near = Some(if name.starts_with(LED) {
            format!("@e[{BROUGHT},c=1]")
        } else {
            format!("@e[name={name},c=1]")
        });
        if name != PIGLIN && self.rng.chance(15) {
            return self.act(who, near, format!("attack {name}"));
        }
        let interact = format!("use-on {name}");
        if !beast.takes.is_empty() && self.rng.chance(60) {
            return self.with(who, beast.takes, near, interact);
        }
        self.close(who);
        self.act(who, near, interact);
        self.players[who].window = beast.window;
        if name == TRADER {
            for step in 1..4 {
                let offer = self.rng.below(3);
                self.later(step, who, None, format!("trade {offer}"));
            }
        }
        if beast.rides {
            self.later(1, who, None, "open");
            let stay = 5 + self.rng.below(10);
            let off = format!("run /ride {} stop_riding", NAMES[who]);
            self.later(stay, who, None, off);
        }
    }

    /// Eat or drink something, or start, end or stop whatever the hand does.
    fn use_in_air(&mut self, who: usize) {
        if self.rng.chance(40) {
            let action = *self.rng.pick(&["use", "use", "finish-use", "let-go"]);
            return self.act(who, None, action);
        }
        if self.rng.chance(20) {
            return self.with(who, &["bundle"], None, "use");
        }
        if self.rng.chance(20) {
            return self.hang_a_painting(who);
        }
        if self.rng.chance(25) {
            // Half of them at a wall, where paintings hang.
            let place = self.rng.chance(50).then(|| self.at_a_wall().0);
            self.with(who, &["trident", "bow"], place, "use");
            let drawn = 2 + DRAW_TICKS / self.shape.pace;
            self.players[who].busy = self.step + drawn;
            return self.later(drawn, who, None, "let-go");
        }
        if self.rng.chance(50) {
            let hurt = format!("run /damage {} 12 magic", NAMES[who]);
            self.later(1, who, None, hurt);
        }
        self.with(who, &MEALS, None, "use");
        let done = 2 + MEAL_TICKS / self.shape.pace;
        self.later(done, who, None, "finish-use");
        if self.rng.chance(75) {
            self.players[who].busy = self.step + done;
        }
    }

    /// Where somebody stands before the west wall and looks at it, and the block
    /// of the wall before it.
    fn at_a_wall(&mut self) -> (String, [i32; 3]) {
        let (low, high) = all_of(&INSIDE);
        let z = low + self.rng.below((high - low + 1) as u32) as i32;
        let wall = [low - 1, GROUND + 1, z];
        let stand = feet([low + 1, GROUND, z]);
        (format!("{stand} facing {}", feet(wall)), wall)
    }

    fn hang_a_painting(&mut self, who: usize) {
        const EAST: u8 = 5;
        let (stand, wall) = self.at_a_wall();
        let click = format!("click {} {EAST}", block(wall));
        self.with(who, &["painting"], Some(stand), click);
    }

    /// Power for something, for a few steps.
    fn power(&mut self, who: usize) {
        let at = block(*self.rng.pick(&POWER));
        let on = format!("run /setblock {at} redstone_block keep");
        self.act(who, None, on);
        let off = format!("run /fill {at} {at} air replace redstone_block");
        let lasts = 1 + self.rng.below(5);
        self.later(lasts, who, None, off);
    }

    /// Any slot of the open screen, seldom one of another screen or under a
    /// stack id that is made up.
    fn slot(&mut self, who: usize) -> String {
        const MAIN: Area = ("inv", 0, 36);
        let window = self.players[who].window;
        let (name, first, len) = match self.rng.below(100) {
            0..40 => MAIN,
            40..45 => ("cursor", 0, 1),
            45..48 => ("armor", 0, 4),
            48..50 => ("offhand", 1, 1),
            50..52 => *self.rng.pick(ELSEWHERE),
            52..60 => (*self.rng.pick(&BUNDLES), 0, 64),
            _ if window.is_empty() => MAIN,
            // What is left in the grid is in the way of every craft.
            _ if window[0].0 == "grid" && self.rng.chance(70) => MAIN,
            _ => *self.rng.pick(window),
        };
        // Close together in a chest, so that what one puts another finds.
        let near = if name == "inv" || self.rng.chance(10) {
            len
        } else {
            len.min(6)
        };
        let slot = first + self.rng.below(u32::from(near)) as u8;
        if self.rng.chance(5) {
            let id = self.rng.below(209) as i32 - 9;
            return format!("{name}:{slot}!{id}");
        }
        format!("{name}:{slot}")
    }

    /// Move, split, swap and drop stacks.
    fn rearrange(&mut self, who: usize) {
        if self.rng.chance(10) {
            let how = *self.rng.pick(&["swap-old", "claim-old"]);
            let [a, b] = [0; 2].map(|_: u8| self.rng.below(36));
            return self.act(who, None, format!("{how} {a} {b}"));
        }
        self.see_to_a_screen(who);
        let bundles = self.rng.chance(20);
        let parts: Vec<String> = (0..=self.rng.below(if bundles { 5 } else { 3 }))
            .map(|_| {
                if bundles {
                    self.handle_bundles()
                } else {
                    self.move_items(who)
                }
            })
            .collect();
        self.act(who, None, format!("request {}", parts.join(" ; ")));
    }

    /// Fill, empty, nest, swap and drop bundles that are much alike, several times
    /// in one request.
    fn handle_bundles(&mut self) -> String {
        let [one, other] = [0; 2].map(|_: u8| {
            let near = if self.rng.chance(20) { 64 } else { 2 };
            let slot = self.rng.below(near);
            format!("{}:{slot}", self.rng.pick(&BUNDLES))
        });
        let loose = "first:minecraft:bundle";
        let (item, ..) = *self.rng.pick(&SUPPLIES);
        match self.rng.below(12) {
            0..3 => format!("take all first:minecraft:{item} {one}"),
            3 => format!("take 1 {one} free"),
            4 => format!("take all {one} cursor:0"),
            5 => format!("take 1 cursor:0 {one}"),
            6 | 7 => format!("take 1 {loose} {one}"),
            8 | 9 => format!("swap {one} {loose}"),
            10 => format!("swap {one} {other}"),
            _ => format!("drop 1 {loose}"),
        }
    }

    fn move_items(&mut self, who: usize) -> String {
        let (from, amount) = if self.rng.chance(40) {
            let (item, ..) = *self.rng.pick(&SUPPLIES);
            (format!("first:minecraft:{item}"), "all".to_owned())
        } else {
            let amount = match self.rng.below(10) {
                0 => "0".to_owned(),
                1 => self.rng.below(256).to_string(),
                2..6 => "all".to_owned(),
                _ => (1 + self.rng.below(16)).to_string(),
            };
            (self.slot(who), amount)
        };
        let to = if self.rng.chance(15) {
            "free".to_owned()
        } else {
            self.slot(who)
        };
        match self.rng.below(10) {
            0..5 => format!("take {amount} {from} {to}"),
            5..7 => format!("place {amount} {from} {to}"),
            7 | 8 => format!("swap {from} {to}"),
            _ => format!("drop {amount} {from}"),
        }
    }

    /// Make something with what the open screen is for, or open one that makes
    /// something.
    fn craft(&mut self, who: usize) {
        let window = self.players[who].window;
        match window.first() {
            Some(&("grid", _, cells)) if self.rng.chance(40) => self.craft_from_book(who, cells),
            Some(&("grid", first, cells)) => self.craft_in_grid(who, first, cells),
            Some(("grindstone", ..)) => self.grind(who),
            Some(("anvil", ..)) => {
                let name = self.rng.below(1000);
                let request = format!(
                    "request take 1 first:minecraft:diamond_sword anvil:1 ; rename sword-{name} ; \
                     consume 1 anvil:1 ; take 1 created:50 free"
                );
                self.act(who, None, request);
            }
            Some(("enchanting", ..)) => self.enchant(who),
            Some(("beacon", ..)) => self.pay_a_beacon(who),
            Some(_) => self.rearrange(who),
            None if self.rng.chance(50) => self.open(who),
            None => {
                let makes = |name: &str| {
                    matches!(
                        name,
                        "grid" | "grindstone" | "anvil" | "enchanting" | "beacon"
                    )
                };
                let stations: Vec<&'static Fixture> = FIXTURES
                    .iter()
                    .filter(|fixture| fixture.window.first().is_some_and(|area| makes(area.0)))
                    .collect();
                let station = *self.rng.pick(&stations);
                let near = self.beside(station.pos);
                self.act(who, Some(near), format!("click {} 1", block(station.pos)));
                self.players[who].window = station.window;
            }
        }
    }

    fn craft_in_grid(&mut self, who: usize, first: u8, cells: u8) {
        let recipe = self.rng.pick(&RECIPES);
        if recipe.cells > cells {
            return self.rearrange(who);
        }
        let times = match recipe.cells {
            1 => 1 + self.rng.below(4),
            _ => 1,
        };
        let id = recipe.id;
        let grid = first..first + recipe.cells;
        let mut parts: Vec<String> = grid
            .clone()
            .map(|cell| {
                format!(
                    "take {times} first:minecraft:{} grid:{cell}",
                    recipe.ingredient
                )
            })
            .collect();
        let craft = parts.len();
        parts.push(format!("craft minecraft:{id} {times}"));
        parts.extend(grid.map(|cell| format!("consume {times} grid:{cell}")));
        let made = times * u32::from(recipe.makes);
        let taken = format!("take {made} created:50 free");
        parts.push(taken.clone());
        // Most crafts are honest; the others keep what they should pay, take what
        // they made twice or not at all, or mix the order up.
        match self.rng.below(12) {
            0 => {
                parts.pop();
            }
            1 => {
                parts.remove(craft + 1);
            }
            2 => parts.push(taken),
            3 => parts.push(format!("craft minecraft:{id} {times}")),
            4 => {
                for last in (1..parts.len()).rev() {
                    let other = self.rng.below(last as u32 + 1) as usize;
                    parts.swap(last, other);
                }
            }
            5 => parts[craft] = format!("craft minecraft:{id} {}", times + 1),
            _ => {}
        }
        self.act(who, None, format!("request {}", parts.join(" ; ")));
    }

    /// Craft from the recipe book, half of the time dyeing one or two boxes or
    /// bundles:
    /// the ingredients come from anywhere, in one or more parts.
    fn craft_from_book(&mut self, who: usize, cells: u8) {
        let recipe = self.rng.pick(&RECIPES);
        let dye = self.rng.chance(50);
        if !dye && recipe.cells > cells {
            return self.rearrange(who);
        }
        let crafts = 1 + self.rng.below(2);
        let mut parts = Vec::new();
        if dye {
            let (id, item) = *self.rng.pick(&DYES);
            parts.push(format!("book {id} {crafts}"));
            for _ in 0..crafts {
                parts.push(format!("consume 1 first:minecraft:{item}"));
            }
            parts.push(format!("consume {crafts} first:minecraft:red_dye"));
            for _ in 0..crafts {
                parts.push("take 1 created:50 free".to_owned());
            }
        } else {
            let (id, item) = (recipe.id, recipe.ingredient);
            parts.push(format!("book minecraft:{id} {crafts}"));
            let needed = crafts * u32::from(recipe.cells);
            let first = self.rng.below(needed);
            for part in [first, needed - first] {
                if part > 0 {
                    parts.push(format!("consume {part} first:minecraft:{item}"));
                }
            }
            let made = crafts * u32::from(recipe.makes);
            parts.push(format!("take {made} created:50 free"));
        }
        // As in the grid, some keep, take or claim what is not theirs.
        match self.rng.below(10) {
            0 => {
                parts.pop();
            }
            1 => {
                parts.remove(1);
            }
            2 => parts.push("take 1 created:50 free".to_owned()),
            3 => parts.push(parts[1].clone()),
            4 => {
                let last = parts.len() - 1;
                parts.swap(1, last);
            }
            _ => {}
        }
        self.act(who, None, format!("request {}", parts.join(" ; ")));
    }

    fn grind(&mut self, who: usize) {
        let two = self.rng.chance(50);
        let more = |part: &'static str| if two { part } else { "" };
        let request = format!(
            "request take 1 first:minecraft:diamond_sword grindstone:16{} ; grind grindstone:16 ; \
             consume 1 grindstone:16{} ; take 1 created:50 free",
            more(" ; take 1 first:minecraft:diamond_sword grindstone-more:17"),
            more(" ; consume 1 grindstone-more:17"),
        );
        self.act(who, None, request);
    }

    /// Pay for a power of the beacon: speed and haste are the ones its one layer
    /// allows. Some ask for more, do not pay, or pay twice.
    fn pay_a_beacon(&mut self, who: usize) {
        let item = *self.rng.pick(&["gold_ingot", "emerald"]);
        let power = *self
            .rng
            .pick(&["1 0", "3 0", "1 0", "3 0", "5 0", "1 10", "0 0"]);
        let mut parts = vec![
            format!("take 1 first:minecraft:{item} beacon:27"),
            format!("beacon {power}"),
            "destroy 1 beacon:27".to_owned(),
        ];
        match self.rng.below(8) {
            0 => {
                parts.pop();
            }
            1 => parts.push(parts[1].clone()),
            2 => parts.push(parts[2].clone()),
            3 => parts.swap(1, 2),
            4 => parts[2] = "take 1 beacon:27 free".to_owned(),
            _ => {}
        }
        self.act(who, None, format!("request {}", parts.join(" ; ")));
    }

    /// Put a sword and lapis into the table, then take one of its offers.
    fn enchant(&mut self, who: usize) {
        let fill = "request take 1 first:minecraft:diamond_sword enchanting:14 ; \
                    take 3 first:minecraft:lapis_lazuli lapis:15";
        self.act(who, None, fill);
        let offer = self.rng.below(3);
        let price = offer + 1;
        let choose = format!(
            "request offer {offer} ; consume 1 enchanting:14 ; consume {price} lapis:15 ; \
             take 1 created:50 free"
        );
        let wait = 1 + self.rng.below(2);
        self.later(wait, who, None, choose);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_seed_always_gives_the_same_list_and_a_file_holds_all_of_it() {
        for shape in [Shape::ours(7, 200), Shape::both(7)] {
            let list = generate(&shape);
            assert_eq!(list, generate(&shape));
            assert_eq!(List::parse(&list.to_string()).as_ref(), Ok(&list));
            let other = generate(&Shape { seed: 8, ..shape });
            assert_ne!(list.steps, other.steps);
        }
    }

    /// Who left does nothing until it joins, and the list ends with everybody
    /// there.
    #[test]
    fn players_that_left_do_nothing_until_they_join() {
        for seed in 1..20 {
            let list = generate(&Shape::ours(seed, 400));
            for player in &list.players {
                let mut away = false;
                for step in list.steps.iter().filter(|step| step.who == *player) {
                    match step.action.as_str() {
                        "leave" => away = true,
                        "join" => away = false,
                        action => assert!(!away, "seed {seed}: {player} is away: {action}"),
                    }
                }
                assert!(!away, "seed {seed}: {player} never came back");
            }
        }
    }

    #[test]
    fn a_file_that_makes_no_sense_is_refused() {
        let head = "format 1\nseed 3\nplayers A B\n";
        let parse = |steps: &str| List::parse(&format!("{head}{steps}"));
        let list = parse("# a comment\n\n4 A close\n4 server /time set noon\n").unwrap();
        assert_eq!((list.seed, list.steps.len()), (3, 2));
        assert_eq!(list.steps[1].action, "/time set noon");
        for wrong in [
            "4 C close",
            "4 A",
            "close",
            "x A close",
            "4 A close\n3 A close",
        ] {
            assert!(parse(wrong).is_err(), "{wrong}");
        }
        assert!(List::parse("format 2\nseed 3\nplayers A\n").is_err());
    }
}
