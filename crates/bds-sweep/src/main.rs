//! Scripted player for the BDS sweep harness (`tools/bds-sweep`).
//!
//! Joins an offline BDS over loopback and plays like a vanilla client so the
//! server simulates it: `PlayerAuthInput` every 50 ms reporting a movement
//! the client simulates itself ([`physics`], against the blocks BDS sends,
//! [`world`]), latency probes answered, teleports, respawns and dimension
//! changes acknowledged, BDS's corrections replayed. The Endstone sweep
//! plugin and plain-BDS scripts (`tools/bds-sweep/player_script.py`) drive
//! it with chat orders:
//!
//! * `bds-sweep:move F S`, `look YAW PITCH`, `sprint on|off`,
//!   `sneak on|off`, `jump [TICKS]`, `glide`: hold movement keys, turn,
//!   press sprint or sneak, jump, open the elytra;
//! * `bds-sweep:mine X Y Z FACE PREDICT`: start destroying the block (block
//!   action `StartDestroyBlock`), then `ContinueDestroyBlock` every tick; when
//!   `PREDICT` > 0, send `PredictDestroyBlock` that many ticks after the start
//!   and stop;
//! * `bds-sweep:stop`: abort the current mining (`AbortDestroyBlock`);
//! * `bds-sweep:pause TICKS`: send no `PlayerAuthInput` for that many ticks
//!   (a frozen client), then carry on where it stopped;
//! * `bds-sweep:attack RUNTIME_ID`: attack that actor with the held item
//!   (`InventoryTransaction` use-item-on-actor, hotbar slot 0 as last sent
//!   by the server).
//! * `bds-sweep:interact RUNTIME_ID`: interact with that actor (shears on a
//!   mooshroom, a bowl to milk it) with the held item, the same way.
//! * `bds-sweep:drop hotbar SLOT COUNT`: closed-screen Q (`COUNT=1`) or
//!   ctrl-Q (`COUNT=stack size`) from hotbar index 0..8;
//! * `bds-sweep:drop inventory SLOT COUNT`: open the native inventory, wait
//!   for `ContainerOpen`, then drop from main-inventory index 0..35;
//! * `bds-sweep:close-inventory`: close the inventory opened by this client.
//! * `bds-sweep:walk DX DY DZ DYAW TICKS FLAGS [DPITCH]`: for the next
//!   `TICKS` inputs, move the reported position by (`DX`, `DY`, `DZ`)
//!   thousandths of a block and turn the yaw (and head yaw) by `DYAW` and the
//!   pitch by `DPITCH` thousandths of a degree each input; `FLAGS` bit 0 also
//!   reports forward movement (`Up`, move vector (0, 1)), bit 1 reports
//!   `VerticalCollision` (standing on the ground);
//! * `bds-sweep:press FLAG...`: add these `PlayerAuthInput` input flags
//!   (lower-case names, `startsneaking`) to the next input only;
//! * `bds-sweep:hold FLAG...` / `bds-sweep:release FLAG...`: add them to
//!   every input from the next one on, until released;
//! * `bds-sweep:use`: use the held item in the air (`InventoryTransaction`
//!   item use `Use`, hotbar slot as last synchronized), the next input
//!   flagged `StartUsingItem`; BDS rejects it for armour and resends the
//!   whole inventory, which refreshes stack net IDs;
//! * `bds-sweep:quit`: close the connection and exit (BDS keeps the player
//!   until the connection times out, about 10 s later);
//! * `bds-sweep:equip-head SLOT` / `bds-sweep:equip-feet SLOT`: open the
//!   inventory (as an inventory drop does) and move one item from hotbar
//!   index SLOT to the head or feet armour slot (`ItemStackRequest` place).
//! * `bds-sweep:craft RECIPE COUNT TO SLOT...`: open the inventory, put one
//!   item of each hotbar index SLOT in the 2 x 2 crafting grid (its first,
//!   second, ... cell; `-` leaves a cell empty), craft the recipe with
//!   network id RECIPE once (each SLOT at most once) and take COUNT of what it makes to hotbar index
//!   TO, in one `ItemStackRequest`, then close the inventory; what a refused
//!   craft leaves in the grid goes back to free hotbar slots;
//! * `bds-sweep:enchant-put ITEM LAPIS COUNT`: with an enchanting table open
//!   (`use-on` it), put one item of hotbar index ITEM in it and COUNT of
//!   hotbar index LAPIS beside it (0: none);
//! * `bds-sweep:request ACTION ; ACTION ; | ACTION ;`: item stack requests
//!   spelled out ([`requests`]), against whatever window is open;
//! * `bds-sweep:open-inventory`: open the own inventory window;
//! * `bds-sweep:old-swap A B` / `old-claim A B`: an old inventory transaction
//!   that swaps two of the 36 main slots, or only claims that B got what A
//!   holds, with the stacks as last sent whole (`resync` first);
//! * `bds-sweep:ride ...`: what the inputs report of the vehicle the client
//!   sits in ([`vehicle`]); `bds-sweep:dismount`: get off;
//! * `bds-sweep:command /LINE ;`: a slash command of the player's own
//!   (`CommandRequest`);
//! * `bds-sweep:permissions ACTOR LEVEL FLAGS`: `RequestPermissions` for the
//!   player with this actor id;
//! * `bds-sweep:enchant-take ITEM LAPIS`: take what is left in the table back
//!   to hotbar indices ITEM and LAPIS (both empty), as a client does before it
//!   closes the window: BDS leaves it in the table otherwise;
//! * `bds-sweep:enchant POSITION LAPIS TO [MAX ELSE]`: ask for the offer
//!   POSITION (0 to 2) of the last `PlayerEnchantOptions`, consuming the item
//!   and LAPIS lapis (0: the request names none), the result to hotbar index
//!   TO; with MAX and ELSE, offer ELSE (paying ELSE + 1 lapis) instead when
//!   POSITION costs more than MAX levels.
//! * `bds-sweep:use X Y Z FACE CX CY CZ TARGET`: use the held stack on the
//!   block at X Y Z (`InventoryTransaction` item use `Place`, the block
//!   click a vanilla client sends to place a block), clicking face FACE at
//!   (CX, CY, CZ)/1000 within the block; TARGET is the clicked block's
//!   network id.
//! * `bds-sweep:sign X Y Z FRONT HEX`: edit the text of the sign at X Y Z
//!   (front side when FRONT is 1, back when 0) to the UTF-8 text HEX (`-`
//!   for empty) the way a client submits an edit: the sign's block-actor
//!   data as the server last sent it, with that side's `Text` replaced, in a
//!   `BlockActorData` packet.
//!
//! Item-use orders, shaped like the vanilla client's packets (the held item is
//! the selected hotbar slot as last sent by the server):
//!
//! * `attack-named NAME`: `attack` the actor whose `AddActor` carried the
//!   name tag `NAME` (`/summon ... <nameTag>`), or has this unique id
//!   (`Entity.id` in a script), or was the last added of this type
//!   (`minecraft:boat`); `interact-named NAME` `interact`s with it the same
//!   way;
//! * `jab`: `InventoryTransaction` item use with the action `UseAsAttack`
//!   (an attack made by the item itself, no target); `jab-input` packs the
//!   same transaction into the next `PlayerAuthInput`
//!   (`PerformItemInteraction`);
//! * `swing`: an `Animate` arm swing (source `attack`) and the next input
//!   flagged `MissedSwing`; `animate` and `missed-swing` send only one of
//!   the two;
//! * `use-on X Y Z FACE`: `use X Y Z ...` clicking the centre of the face,
//!   with the block's network id as last sent by the server; `use-at X Y Z
//!   FACE CX CY CZ` clicks that point of the block (thousandths);
//! * `release-item` / `consume`: item release `Release` / `Use`;
//! * `pick X Y Z DATA`: `BlockPickRequest` for the block there, with its
//!   block actor's data when DATA is 1;
//! * `select SLOT`: `MobEquipment` selecting hotbar index 0..8;
//! * `flags A,B` / `held-flags A,B`: input flags by any name (`Jumpdown`,
//!   `Startgliding`, ...) on the next input only (`press`), or on every
//!   input, replacing the held set, until `held-flags none`;
//! * `action NAME X Y Z FACE`: one raw block action with the next input
//!   (`start`, `continue`, `crack`, `predict`, `abort`, `stop`,
//!   `creative-destroy`); several on one tick share the input.
//! * `subchunks CX CY CZ COPIES ENTRIES`: `COPIES` identical
//!   `SubChunkRequest`s centred on sub-chunk (CX, CY, CZ), each naming
//!   `ENTRIES` offsets: columns -8..7 in x, then in z, then the next sub-chunk
//!   up (a flooding client). They name the player's dimension;
//!   `subchunks-in DIMENSION CX ...` names another.
//!
//! Dimension orders ([`dimension`]):
//!
//! * `dimension-ack now|loaded|never|INPUTS`: when the client answers the next
//!   `ChangeDimension`s with `ChangeDimensionAck` (`now` by default);
//! * `loading-screen on|off`: whether it reports its loading screen around the
//!   answer (`ServerboundLoadingScreen`, on by default);
//! * `dimension-done`: answer now, whether a change is pending or not;
//! * `screen-start` / `screen-done`: only the start or the end of a loading
//!   screen, with the pending change's id;
//! * `dimension-stay on|off`: keep the old position through the next changes and
//!   teleports;
//! * `credits-done`: say the end credits are over (`ShowCredits`).
//!
//! `--script FILE` drives the client without the plugin, against any
//! server: one `TICK ORDER` line per step, run when the client's input tick
//! reaches `TICK`; `ORDER` is an order above without the `bds-sweep:` prefix,
//! a slash command (sent as `CommandRequest`, so the player must be an
//! operator), or `exit` to leave. Blank lines and `#` comments are skipped.
//!
//! Drop orders require server-synchronized nonempty slots with stack net IDs.
//! Inventory drops leave the screen open; hotbar drops close it first.
//! `--capture-dir DIR` records the entire session, including login and both
//! directions, in `DIR/packets.jsonl` using the client-diff wire recorder.
//! Packets are flushed as recorded and again on session completion/error.
//!
//! `--also NAME` (repeatable) logs further clients in from the same
//! process, a few seconds apart, for lockstep play ([`lockstep`]): the sweep
//! plugin then decides tick by tick what each client sends.
//!
//! Exits successfully when the server closes the session.

use bds_sweep::scenario::FlagSource;
use bds_sweep::{physics, scenario, world};
use unastar_rules::math;

mod dimension;
mod lockstep;

use anyhow::{Context, Result, bail, ensure};
use bds_extractor::transport::{self, TransportKind};
use clap::Parser;
use client_diff::recording::{self, Recorder, RecordingTransport};
use jolyne::stream::client::ClientHandshakeConfig;
use jolyne::{
    BedrockStream, Client, ClientConfig, GameData, JolyneError, Play,
    stream::{Handshake, transport::Transport},
    valentine::{
        ActorRuntimeId, ActorUniqueId, AnimatePacket, BlockActorDataPacket, BlockPickRequestPacket,
        BlockPos, CerealizerNetworkItemStackDescriptorSerializedData, CommandOriginData,
        CommandRequestPacket, ContainerClosePacket, DataItemEntryPayload, DimensionType,
        EnumsAnimatePacketPayloadAction, EnumsClientPlayMode, EnumsContainerEnumName,
        EnumsHandSlot, EnumsInputMode, EnumsInteractPacketPayloadAction, EnumsInventorySourceType,
        EnumsItemReleaseInventoryTransactionActionType, EnumsItemStackRequestActionType,
        EnumsItemUseInventoryTransactionActionType,
        EnumsItemUseInventoryTransactionClientCooldownState,
        EnumsItemUseInventoryTransactionPredictedResult,
        EnumsItemUseInventoryTransactionTriggerType,
        EnumsItemUseOnActorInventoryTransactionActionType, EnumsMobEffectPacketPayloadEvent,
        EnumsNewInteractionModel, EnumsPlayerActionType,
        EnumsPlayerAuthInputPacketPayloadInputData, EnumsPlayerRespawnState, FullContainerName,
        InteractPacket, InventoryAction, InventorySlotPacket, InventorySource,
        InventoryTransaction, InventoryTransactionPacket, InventoryTransactionPacketTransaction,
        ItemReleaseInventoryTransaction, ItemStackRequestCerealConsumeActionData,
        ItemStackRequestCerealCraftRecipeActionData, ItemStackRequestCerealDropActionData,
        ItemStackRequestCerealPlaceActionData, ItemStackRequestCerealSlotInfoData,
        ItemStackRequestPacket, ItemStackRequestPacketDataRequestData,
        ItemStackRequestPacketDataRequestDataActionsItem, ItemUseInventoryTransaction,
        ItemUseOnActorInventoryTransaction, McpePacket, McpePacketData, McpePacketName,
        MobEquipmentPacket, NormalTransactionData, PackedItemUseLegacyInventoryTransaction,
        PlayerActionPacket, PlayerAuthInputPacket, PlayerBlockActionData, PlayerInputTick,
        RequestPermissionsPacket, RespawnPacket, ShowCreditsPacket,
        TypedClientNetIdstructItemStackRequestIdTagint32T0, TypedServerNetIdstructRecipeNetIdTag,
        Vec2, Vec3, actor_flags,
    },
};
use physics::{Body, Changes, Controls};
use std::collections::{HashMap, VecDeque};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tracing::{info, warn};

mod nbt;
mod requests;
mod vehicle;

#[derive(Parser, Debug)]
#[command(about = "Idle scripted player for BDS sweeps")]
struct Args {
    #[arg(long, default_value = "127.0.0.1:19132")]
    addr: SocketAddr,
    /// What the server speaks: BDS 1.26.51 is measured over RakNet, 1.26.71
    /// knows only NetherNet.
    #[arg(long, value_enum, default_value_t)]
    transport: TransportKind,
    #[arg(long, default_value = "BDSSweep")]
    name: String,
    /// Login timeout in seconds
    #[arg(long, default_value = "120")]
    timeout: u64,
    /// Record both packet directions (login included) to DIR/packets.jsonl.
    #[arg(long)]
    capture_dir: Option<PathBuf>,
    /// Connect from this local address. BDS holds back a second login from
    /// one address; on Windows and Linux all of 127.0.0.0/8 is the machine
    /// itself.
    #[arg(long, requires = "capture_dir")]
    from: Option<std::net::IpAddr>,
    /// Log in with this identity UUID (a random one otherwise), so a
    /// rejoining player keeps its saved data.
    #[arg(long)]
    uuid: Option<uuid::Uuid>,
    /// Play this movement corpus (`tools/movement-diff/corpus.json`) when
    /// the `scenarios` order arrives.
    #[arg(long)]
    scenarios: Option<PathBuf>,
    /// Where to write each scenario's runtime id and first input tick.
    #[arg(long, requires = "scenarios")]
    scenario_log: Option<PathBuf>,
    /// How far off the scenario's reported position is, per axis
    /// (`x,y,z`; harness validation reruns with other offsets).
    #[arg(long, requires = "scenarios", value_delimiter = ',', num_args = 1,
          allow_hyphen_values = true, default_values_t = SCENARIO_OFFSET)]
    scenario_offset: Vec<f32>,
    /// Where a scenario's derived input flags come from.
    #[arg(long, requires = "scenarios", value_enum, default_value_t = FlagSource::Simulation)]
    flag_source: FlagSource,
    /// Run the timed orders and commands of this file (see the crate docs).
    #[arg(long)]
    script: Option<PathBuf>,
    /// Log in another client with this name from the same process (in
    /// order, `--stagger` seconds apart) for lockstep play; its capture goes
    /// to CAPTURE_DIR/NAME/packets.jsonl.
    #[arg(long)]
    also: Vec<String>,
    /// Seconds between the logins of `--also` clients (BDS refuses a
    /// loopback login right after another).
    #[arg(long, default_value = "7")]
    stagger: u64,
    /// Milliseconds after a lockstep tick line arrives at which its steps
    /// are sent (see the `lockstep` module).
    #[arg(long, default_value = "0")]
    lockstep_delay_ms: u64,
}

/// A mining order in progress.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Mining {
    pos: [i32; 3],
    face: i32,
    /// Ticks after the start at which to predict the break; 0 = never.
    predict_after: u32,
    elapsed: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DropSource {
    Hotbar,
    Inventory,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct DropOrder {
    source: DropSource,
    slot: u8,
    count: u8,
}

/// A block click with the held stack.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct UseOrder {
    pos: [i32; 3],
    face: u8,
    /// Click position within the block, in thousandths.
    click: [i32; 3],
    /// Network id of the clicked block; `None` for the one the server last
    /// sent.
    target: Option<u32>,
}

/// A sign text edit.
#[derive(Debug, Clone, PartialEq, Eq)]
struct SignOrder {
    pos: [i32; 3],
    front: bool,
    text: String,
}

#[derive(Debug, Clone, PartialEq)]
enum Order {
    Mine(Mining),
    Stop,
    /// Release the button: `StopDestroyBlock` (the default position, as a
    /// client sends it) and no more mining.
    Release,
    /// Send no input for this many ticks.
    Pause(u32),
    /// Send this many more inputs right after this tick's input, at once (a
    /// client running faster than real time).
    Burst(u32),
    /// Attack the actor with this runtime id with the held item.
    Attack(u64),
    /// Interact with the actor with this runtime id using the held item.
    Interact(u64),
    /// Attack the actor added with this name tag.
    AttackNamed(String),
    /// Interact with the actor added with this name tag.
    InteractNamed(String),
    /// Item stack requests spelled out ([`requests`]).
    Request(requests::RequestOrder),
    /// A slash command of the player's own (`CommandRequest`).
    Command(String),
    /// Ask for the own inventory window.
    OpenInventory,
    /// The transaction clients sent before stack requests: two slots of the main
    /// inventory change places, or (not honest) the second is only claimed to
    /// have got what the first holds.
    OldSwap {
        slots: [usize; 2],
        honest: bool,
    },
    /// What the inputs say about the vehicle the client sits in ([`vehicle`]).
    Ride(vehicle::RideOrder),
    /// `Interact` `StopRiding`: get off, as the client's button does.
    Dismount,
    /// `RequestPermissions` for the player with this actor id: level and
    /// custom ability flags, as the pause screen sends them.
    Permissions {
        target: i64,
        level: i32,
        flags: u16,
    },
    /// Item use `UseAsAttack`: the held item attacks by itself.
    Jab,
    /// [`Order::Jab`] packed into the next `PlayerAuthInput`
    /// (`PerformItemInteraction`) instead of its own packet.
    JabInput,
    /// An arm swing that hit nothing: [`Order::Animate`] and
    /// [`Order::MissedSwing`] together, as a vanilla client sends it.
    Swing,
    /// Only the `Animate` arm swing.
    Animate,
    /// Only the `MissedSwing` input flag.
    MissedSwing,
    /// `copies` identical `SubChunkRequest`s ([`subchunk_flood`]).
    SubChunks {
        /// The dimension named; `None`: the player's.
        dimension: Option<i32>,
        center: [i32; 3],
        copies: u32,
        entries: u32,
    },
    /// When a `ChangeDimension` is answered.
    DimensionAck(dimension::Answer),
    /// Whether the loading screen is reported around that answer.
    LoadingScreen(bool),
    /// Answer a `ChangeDimension` now.
    DimensionDone,
    /// Only the start (or end) of a loading screen.
    Screen(bool),
    /// Keep the old position through dimension changes and teleports.
    DimensionStay(bool),
    /// The end credits are over.
    CreditsDone,
    /// Item release `Release`.
    ReleaseItem,
    /// Item release `Use` (finish eating or drinking).
    Consume,
    /// `PlayerAction` StopSleeping: leave the bed, as the client's wake-up
    /// button does.
    StopSleeping,
    /// Select a hotbar index.
    Select(u8),
    /// Input flags for every input from now on, replacing the held set
    /// (empty clears it).
    HeldFlags(Vec<EnumsPlayerAuthInputPacketPayloadInputData>),
    /// One raw block action with the next input (several on one tick go in
    /// the same input, in script order).
    Action(EnumsPlayerActionType, [i32; 3], i32),
    Drop(DropOrder),
    CloseInventory,
    /// Pick the block there (with its block actor's data, or without).
    Pick([i32; 3], bool),
    Walk(Walk),
    /// Input flags for the next `PlayerAuthInput` only.
    Press(Vec<EnumsPlayerAuthInputPacketPayloadInputData>),
    /// Input flags for every `PlayerAuthInput` until released.
    Hold(Vec<EnumsPlayerAuthInputPacketPayloadInputData>),
    ReleaseFlags(Vec<EnumsPlayerAuthInputPacketPayloadInputData>),
    /// Use the held item in the air (item use `Use`, the next input flagged
    /// `StartUsingItem`).
    UseItem,
    /// Ask the server for the whole inventory (inventory mismatch).
    Resync,
    /// Offset the position attacks claim.
    Claim([f32; 3]),
    /// Name this hotbar slot (and its item) in attacks; `None`: the held one.
    ClaimSlot(Option<u8>),
    /// Leave the server.
    Quit,
    /// Move one item of this hotbar slot to an armour slot (0 head, 3 feet).
    Equip {
        slot: u8,
        armour: u8,
    },
    /// Craft one recipe in the inventory's grid.
    Craft(CraftOrder),
    /// Put an item and lapis in the open enchanting table.
    EnchantPut(EnchantPut),
    /// Ask for one of the offers it answered with.
    Enchant(EnchantOrder),
    /// Take what is left in the table back to these hotbar indices (item, lapis).
    EnchantTake([u8; 2]),
    /// Hold the movement keys: forward (W +) and strafe (A +), each -1..=1.
    Move {
        forward: f32,
        strafe: f32,
    },
    /// Turn to this yaw and pitch (degrees).
    Look {
        yaw: f32,
        pitch: f32,
    },
    /// Hold or release the sprint key.
    Sprint(bool),
    /// Hold or release the sneak key.
    Sneak(bool),
    /// Hold the jump key for this many ticks.
    Jump(u32),
    /// Open the elytra (start gliding) while in the air.
    Glide,
    /// Use the held stack on a block face.
    Use(UseOrder),
    Sign(SignOrder),
    /// How server teleports are taken from now on.
    Teleports(TeleportMode),
    /// Whether corrections are rewound.
    Corrections(bool),
    /// Report the position this far (thousandths of a block) from the body.
    Offset([i64; 3]),
    /// Grow the offset by this much (thousandths of a block) every input.
    Drift([i64; 3]),
    /// Claim this speed in every input, whatever the body does; `None` ends it.
    ClaimSpeed(Option<[i64; 3]>),
    /// Play the movement corpus given with `--scenarios`.
    Scenarios,
}

/// How the client takes a server teleport (`MovePlayer`, a respawn's
/// position): the vanilla way, or a probe of what BDS does with the inputs
/// sent before the acknowledgement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TeleportMode {
    /// Move there and say `HandledTeleport` with the next input.
    Follow,
    /// Keep moving from where the player was for this many inputs, then
    /// follow.
    Late(u32),
    /// Never move there, never say `HandledTeleport`.
    Ignore,
    /// Say `HandledTeleport` with the next input without moving there.
    Fake,
}

/// A teleport a `Late` client has not followed yet.
#[derive(Debug, Clone, Copy, PartialEq)]
struct PendingTeleport {
    /// Inputs left before it is followed.
    inputs: u32,
    position: [f32; 3],
    on_ground: bool,
    pitch: f32,
    yaw: f32,
}

/// A scripted walk: per-input position and yaw steps, in thousandths of a
/// block and of a degree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Walk {
    step: [i64; 3],
    turn: i64,
    tilt: i64,
    remaining: u32,
    forward: bool,
    grounded: bool,
}

/// An input flag by its name, any case (`Jumpdown`, `startgliding`, ...),
/// for the `press`, `hold`, `release`, `flags` and `held-flags` orders.
fn input_flag(name: &str) -> Option<EnumsPlayerAuthInputPacketPayloadInputData> {
    use EnumsPlayerAuthInputPacketPayloadInputData::*;
    Some(match name.to_ascii_lowercase().as_str() {
        "ascend" => Ascend,
        "descend" => Descend,
        "northjump" => NorthJump,
        "jumpdown" => JumpDown,
        "sprintdown" => SprintDown,
        "changeheight" => ChangeHeight,
        "jumping" => Jumping,
        "autojumpinginwater" => AutoJumpingInWater,
        "sneaking" => Sneaking,
        "sneakdown" => SneakDown,
        "up" => Up,
        "down" => Down,
        "left" => Left,
        "right" => Right,
        "upleft" => UpLeft,
        "upright" => UpRight,
        "wantup" => WantUp,
        "wantdown" => WantDown,
        "wantdownslow" => WantDownSlow,
        "wantupslow" => WantUpSlow,
        "sprinting" => Sprinting,
        "ascendblock" => AscendBlock,
        "descendblock" => DescendBlock,
        "sneaktoggledown" => SneakToggleDown,
        "persistsneak" => PersistSneak,
        "startsprinting" => StartSprinting,
        "stopsprinting" => StopSprinting,
        "startsneaking" => StartSneaking,
        "stopsneaking" => StopSneaking,
        "startswimming" => StartSwimming,
        "stopswimming" => StopSwimming,
        "startjumping" => StartJumping,
        "startgliding" => StartGliding,
        "stopgliding" => StopGliding,
        "performiteminteraction" => PerformItemInteraction,
        "performblockactions" => PerformBlockActions,
        "performitemstackrequest" => PerformItemStackRequest,
        "handledteleport" => HandledTeleport,
        "emoting" => Emoting,
        "missedswing" => MissedSwing,
        "startcrawling" => StartCrawling,
        "stopcrawling" => StopCrawling,
        "startflying" => StartFlying,
        "stopflying" => StopFlying,
        "clientackserverdata" => ClientAckServerData,
        "isinclientpredictedvehicle" => IsInClientPredictedVehicle,
        "paddlingleft" => PaddlingLeft,
        "paddlingright" => PaddlingRight,
        "blockbreakingdelayenabled" => BlockBreakingDelayEnabled,
        "horizontalcollision" => HorizontalCollision,
        "verticalcollision" => VerticalCollision,
        "downleft" => DownLeft,
        "downright" => DownRight,
        "startusingitem" => StartUsingItem,
        "iscamerarelativemovementenabled" => IsCameraRelativeMovementEnabled,
        "isrotcontrolledbymovedirection" => IsRotControlledByMoveDirection,
        "startspinattack" => StartSpinAttack,
        "stopspinattack" => StopSpinAttack,
        "ishotbaronlytouch" => IsHotbarOnlyTouch,
        "jumpreleasedraw" => JumpReleasedRaw,
        "jumppressedraw" => JumpPressedRaw,
        "jumpcurrentraw" => JumpCurrentRaw,
        "sneakreleasedraw" => SneakReleasedRaw,
        "sneakpressedraw" => SneakPressedRaw,
        "sneakcurrentraw" => SneakCurrentRaw,
        _ => return None,
    })
}

/// The input flags named by the rest of an order: each word's leading
/// letters (the order may arrive inside escaped JSON text), at least one.
fn input_flags<'a>(
    words: impl Iterator<Item = &'a str>,
) -> Option<Vec<EnumsPlayerAuthInputPacketPayloadInputData>> {
    let flags: Vec<_> = words
        .map(|word| {
            let name: String = word
                .chars()
                .take_while(char::is_ascii_alphanumeric)
                .collect();
            input_flag(&name)
        })
        .take_while(Option::is_some)
        .flatten()
        .collect();
    (!flags.is_empty()).then_some(flags)
}

/// The first `n` numbers of an order. The order arrives inside the Debug
/// form of the text body, so the last number is followed by the closing
/// quote.
fn numbers<'a>(words: impl Iterator<Item = &'a str>, n: usize) -> Option<Vec<i64>> {
    let numbers: Vec<i64> = words
        .take(n)
        .map(|word| word.trim_end_matches(|c: char| !c.is_ascii_digit()).parse())
        .collect::<Result<_, _>>()
        .ok()?;
    (numbers.len() == n).then_some(numbers)
}

/// The first `n` decimal numbers of an order (signs and fractions allowed;
/// trailing quotes or escapes after the last are ignored).
fn decimals<'a>(words: impl Iterator<Item = &'a str>, n: usize) -> Option<Vec<f32>> {
    let values: Vec<f32> = words
        .take(n)
        .map(|word| {
            word.trim_end_matches(|c: char| !c.is_ascii_digit())
                .parse::<f32>()
                .ok()
                .filter(|v| v.is_finite())
        })
        .collect::<Option<_>>()?;
    (values.len() == n).then_some(values)
}

/// `on` or `off` (leading letters of the word).
fn switch(word: Option<&str>) -> Option<bool> {
    let word: String = word?
        .chars()
        .take_while(char::is_ascii_alphabetic)
        .collect();
    match word.as_str() {
        "on" => Some(true),
        "off" => Some(false),
        _ => None,
    }
}

/// The order word itself: its leading letters and dashes.
fn order_word(word: &str) -> &str {
    let end = word
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
        .unwrap_or(word.len());
    &word[..end]
}

/// The click position a vanilla client sends for a block face: the face's
/// centre, in thousandths of a block.
fn face_centre(face: u8) -> [i32; 3] {
    match face {
        0 => [500, 0, 500],
        1 => [500, 1000, 500],
        2 => [500, 500, 0],
        3 => [500, 500, 1000],
        4 => [0, 500, 500],
        _ => [1000, 500, 500],
    }
}

/// A `SubChunkRequest` centred on sub-chunk `center` naming `entries`
/// offsets: columns -8..7 in x, then in z, then the next sub-chunk up.
fn subchunk_flood(
    dimension: i32,
    center: [i32; 3],
    entries: u32,
) -> jolyne::valentine::SubChunkRequestPacket {
    use jolyne::valentine::types::{SubChunkPacketPayloadSubChunkPosOffset, SubChunkPos};
    let offset = |i: u32| SubChunkPacketPayloadSubChunkPosOffset {
        subchunk_offset_x: (i % 16) as i8 - 8,
        subchunk_offset_y: ((i / 256) % 128) as i8,
        subchunk_offset_z: ((i / 16) % 16) as i8 - 8,
    };
    jolyne::valentine::SubChunkRequestPacket {
        dimension_type: DimensionType { value: dimension },
        center_pos: SubChunkPos {
            subchunk_position_x: center[0],
            subchunk_position_y: center[1],
            subchunk_position_z: center[2],
        },
        sub_chunk_position_offset_list: (0..entries).map(offset).collect(),
    }
}

/// Whether [`Player::handle`] reads this packet: the client decodes no other.
fn player_reads(name: McpePacketName) -> bool {
    matches!(
        name,
        McpePacketName::MovePlayerPacket
            | McpePacketName::CorrectPlayerMovePredictionPacket
            | McpePacketName::ChangeDimensionPacket
            | McpePacketName::RespawnPacket
            | McpePacketName::NetworkStackLatencyPacket
            | McpePacketName::TextPacket
            | McpePacketName::InventoryContentPacket
            | McpePacketName::InventorySlotPacket
            | McpePacketName::InventoryTransactionPacket
            | McpePacketName::ItemStackResponsePacket
            | McpePacketName::UpdateTradePacket
            | McpePacketName::UpdateEquipPacket
            | McpePacketName::PlayerEnchantOptionsPacket
            | McpePacketName::ContainerOpenPacket
            | McpePacketName::ContainerClosePacket
            | McpePacketName::SetActorMotionPacket
            | McpePacketName::UpdateAttributesPacket
            | McpePacketName::SetActorDataPacket
            | McpePacketName::MobEffectPacket
            | McpePacketName::LevelChunkPacket
            | McpePacketName::SubChunkPacket
            | McpePacketName::UpdateBlockPacket
            | McpePacketName::UpdateSubChunkBlocksPacket
            | McpePacketName::BlockActorDataPacket
            | McpePacketName::AddActorPacket
            | McpePacketName::SetActorLinkPacket
            | McpePacketName::MoveActorDeltaPacket
            | McpePacketName::MoveActorAbsolutePacket
    )
}

/// A slot an item stack request names.
fn slot_info(
    container_name: EnumsContainerEnumName,
    slot: u8,
    net_id_variant: i32,
) -> ItemStackRequestCerealSlotInfoData {
    ItemStackRequestCerealSlotInfoData {
        fullcontainername: FullContainerName {
            container_name,
            dynamic_id: None,
        },
        slot,
        net_id_variant,
    }
}

/// An `ItemStackRequest` packet with one request.
fn stack_request(
    id: i32,
    actions: Vec<ItemStackRequestPacketDataRequestDataActionsItem>,
) -> McpePacket {
    McpePacket::from(ItemStackRequestPacket {
        requests: vec![ItemStackRequestPacketDataRequestData {
            client_request_id: TypedClientNetIdstructItemStackRequestIdTagint32T0 { id },
            actions,
            ..Default::default()
        }],
    })
}

/// A `craft` order: one craft in the inventory's 2 x 2 grid.
#[derive(Debug, Clone, PartialEq, Eq)]
struct CraftOrder {
    recipe: u32,
    /// How many of the result the craft makes.
    count: u8,
    /// The hotbar index the result goes to.
    to: u8,
    /// Per grid cell, the hotbar index one item is taken from.
    grid: Vec<Option<u8>>,
}

impl CraftOrder {
    fn parse<'a>(mut words: impl Iterator<Item = &'a str>) -> Option<Self> {
        let head = numbers(words.by_ref().take(3), 3)?;
        let hotbar = |slot: u8| (slot < 9).then_some(slot);
        // The end of the chat line is glued to the last cell; whatever
        // follows the order is not a cell.
        let grid: Vec<_> = words
            .map(|word| word.trim_end_matches(|c: char| !c.is_ascii_digit() && c != '-'))
            .map_while(|word| match word {
                "-" => Some(None),
                _ => word.parse().ok().and_then(hotbar).map(Some),
            })
            .take(4)
            .collect();
        // Each cell takes from a slot of its own: what a second move from one
        // slot has to call the stack is not worth finding out here.
        let mut slots: Vec<u8> = grid.iter().copied().flatten().collect();
        slots.sort_unstable();
        let distinct = slots.windows(2).all(|pair| pair[0] != pair[1]);
        (!slots.is_empty() && distinct).then_some(Self {
            recipe: u32::try_from(head[0]).ok()?,
            count: u8::try_from(head[1]).ok()?,
            to: u8::try_from(head[2]).ok().and_then(hotbar)?,
            grid,
        })
    }
}

/// Slots of the enchanting table's item and lapis.
const ENCHANT_INPUT: u8 = 14;
const ENCHANT_MATERIAL: u8 = 15;

/// An `enchant-put` order: hotbar indices, and how much lapis.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct EnchantPut {
    item: u8,
    lapis: u8,
    count: u8,
}

/// An `enchant` order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct EnchantOrder {
    position: u8,
    /// Lapis the request consumes; 0: it names none.
    lapis: u8,
    /// The hotbar index the result goes to.
    to: u8,
    /// The most levels `position` may cost, and the offer to take otherwise.
    unless: Option<(u8, u8)>,
}

impl EnchantOrder {
    fn parse<'a>(mut words: impl Iterator<Item = &'a str>) -> Option<Self> {
        let byte = |value: i64| u8::try_from(value).ok();
        let head = numbers(words.by_ref().take(3), 3)?;
        // Whatever else follows the order in a chat line is no price limit.
        let tail = numbers(words.take(2), 2);
        let unless = match tail.as_deref() {
            Some([max, other]) => Some((byte(*max)?, byte(*other).filter(|p| *p < 3)?)),
            _ => None,
        };
        Some(Self {
            position: byte(head[0]).filter(|position| *position < 3)?,
            lapis: byte(head[1])?,
            to: byte(head[2]).filter(|slot| *slot < 9)?,
            unless,
        })
    }
}

/// Parses a plugin order from a chat message (anywhere in the text).
fn parse_order(text: &str) -> Option<Order> {
    let rest = &text[text.find("bds-sweep:")? + "bds-sweep:".len()..];
    let mut words = rest.split_whitespace();
    let first = words.next()?;
    match order_word(first) {
        "move" => {
            let values = decimals(words, 2)?;
            let in_range = |v: f32| (-1.0..=1.0).contains(&v);
            return (in_range(values[0]) && in_range(values[1])).then_some(Order::Move {
                forward: values[0],
                strafe: values[1],
            });
        }
        "look" => {
            let values = decimals(words, 2)?;
            return (-90.0..=90.0).contains(&values[1]).then_some(Order::Look {
                yaw: values[0],
                pitch: values[1],
            });
        }
        "sprint" => return Some(Order::Sprint(switch(words.next())?)),
        "sneak" => return Some(Order::Sneak(switch(words.next())?)),
        "jump" => {
            let ticks = match words.next() {
                Some(word) if word.starts_with(|c: char| c.is_ascii_digit()) => {
                    u32::try_from(numbers(std::iter::once(word), 1)?[0]).ok()?
                }
                _ => 1,
            };
            return (ticks > 0).then_some(Order::Jump(ticks));
        }
        "glide" => return Some(Order::Glide),
        "jab" => return Some(Order::Jab),
        "jab-input" => return Some(Order::JabInput),
        "swing" => return Some(Order::Swing),
        "animate" => return Some(Order::Animate),
        "missed-swing" => return Some(Order::MissedSwing),
        "release-item" => return Some(Order::ReleaseItem),
        "resync" => return Some(Order::Resync),
        "stop-sleeping" => return Some(Order::StopSleeping),
        "dimension-done" => return Some(Order::DimensionDone),
        "screen-start" => return Some(Order::Screen(true)),
        "screen-done" => return Some(Order::Screen(false)),
        "credits-done" => return Some(Order::CreditsDone),
        "claim" => {
            let values = decimals(words, 3)?;
            return Some(Order::Claim([values[0], values[1], values[2]]));
        }
        "claim-slot" => {
            let word = words.next()?;
            if word.starts_with("off") {
                return Some(Order::ClaimSlot(None));
            }
            let slot = u8::try_from(numbers(std::iter::once(word), 1)?[0]).ok()?;
            return (slot < 9).then_some(Order::ClaimSlot(Some(slot)));
        }
        "consume" => return Some(Order::Consume),
        word @ ("subchunks" | "subchunks-in") => {
            let dimension = match word {
                "subchunks" => None,
                _ => Some(i32::try_from(numbers(words.by_ref(), 1)?[0]).ok()?),
            };
            let values = numbers(words, 5)?;
            let copies = u32::try_from(values[3]).ok()?;
            let entries = u32::try_from(values[4]).ok()?;
            return Some(Order::SubChunks {
                dimension,
                center: [values[0] as i32, values[1] as i32, values[2] as i32],
                copies,
                entries,
            });
        }
        keyword @ ("flags" | "held-flags") => {
            let flags = words
                .next()
                .map(|list| {
                    list.trim_end_matches(|c: char| !c.is_ascii_alphanumeric())
                        .split(',')
                        .filter(|name| !name.is_empty() && *name != "none")
                        .map(input_flag)
                        .collect::<Option<Vec<_>>>()
                })
                .unwrap_or(Some(Vec::new()))?;
            return Some(if keyword == "flags" {
                Order::Press(flags)
            } else {
                Order::HeldFlags(flags)
            });
        }
        keyword @ ("attack-named" | "interact-named") => {
            let name = words
                .next()?
                .trim_end_matches(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                .to_owned();
            return (!name.is_empty()).then(|| {
                if keyword == "attack-named" {
                    Order::AttackNamed(name)
                } else {
                    Order::InteractNamed(name)
                }
            });
        }
        "request" => return requests::RequestOrder::parse(words).map(Order::Request),
        "command" => {
            // Up to the last ` ;`: the chat line goes on after it.
            let text = rest[first.len()..].rsplit_once(" ;")?.0.trim();
            return text
                .starts_with('/')
                .then(|| Order::Command(text.replace("\\\"", "\"")));
        }
        "open-inventory" => return Some(Order::OpenInventory),
        "old-swap" | "old-claim" => {
            let slots = numbers(words, 2)?;
            let slot = |at: usize| usize::try_from(slots[at]).ok().filter(|slot| *slot < 36);
            return Some(Order::OldSwap {
                slots: [slot(0)?, slot(1)?],
                honest: first == "old-swap",
            });
        }
        "ride" => return vehicle::RideOrder::parse(words).map(Order::Ride),
        "dismount" => return Some(Order::Dismount),
        "pick" => {
            let values = numbers(words, 4)?;
            return Some(Order::Pick(
                [values[0] as i32, values[1] as i32, values[2] as i32],
                values[3] != 0,
            ));
        }
        "permissions" => {
            let values = numbers(words, 3)?;
            return Some(Order::Permissions {
                target: values[0],
                level: i32::try_from(values[1]).ok()?,
                flags: u16::try_from(values[2]).ok()?,
            });
        }
        keyword @ ("use-on" | "use-at") => {
            let centre = keyword == "use-on";
            let values = numbers(words, if centre { 4 } else { 7 })?;
            let face = u8::try_from(values[3]).ok().filter(|face| *face <= 5)?;
            return Some(Order::Use(UseOrder {
                pos: [values[0] as i32, values[1] as i32, values[2] as i32],
                face,
                click: if centre {
                    face_centre(face)
                } else {
                    [values[4] as i32, values[5] as i32, values[6] as i32]
                },
                target: None,
            }));
        }
        "select" => {
            return Some(Order::Select(
                u8::try_from(numbers(words, 1)?[0])
                    .ok()
                    .filter(|slot| *slot < 9)?,
            ));
        }
        "action" => {
            use EnumsPlayerActionType::*;
            let action = match words.next()? {
                "start" => StartDestroyBlock,
                "continue" => ContinueDestroyBlock,
                "crack" => CrackBlock,
                "predict" => PredictDestroyBlock,
                "abort" => AbortDestroyBlock,
                "stop" => StopDestroyBlock,
                "creative-destroy" => CreativeDestroyBlock,
                _ => return None,
            };
            let values = numbers(words, 4)?;
            return Some(Order::Action(
                action,
                [values[0] as i32, values[1] as i32, values[2] as i32],
                values[3] as i32,
            ));
        }
        _ => {}
    }
    match first {
        "stop" | "stop\"" => Some(Order::Stop),
        // Bare: release the mining button; with flags: stop holding them.
        word if word.starts_with("release") && !word[7..].starts_with(char::is_alphanumeric) => {
            Some(match input_flags(words) {
                Some(flags) => Order::ReleaseFlags(flags),
                None => Order::Release,
            })
        }
        "pause" => Some(Order::Pause(u32::try_from(numbers(words, 1)?[0]).ok()?)),
        "burst" => Some(Order::Burst(u32::try_from(numbers(words, 1)?[0]).ok()?)),
        "mine" => {
            let numbers = numbers(words, 5)?;
            let [x, y, z, face, predict_after] = numbers[..] else {
                return None;
            };
            Some(Order::Mine(Mining {
                pos: [x as i32, y as i32, z as i32],
                face: face as i32,
                predict_after: u32::try_from(predict_after).ok()?,
                elapsed: 0,
            }))
        }
        "attack" => Some(Order::Attack(u64::try_from(numbers(words, 1)?[0]).ok()?)),
        "interact" => Some(Order::Interact(u64::try_from(numbers(words, 1)?[0]).ok()?)),
        "drop" => {
            let source = match words.next()? {
                "hotbar" => DropSource::Hotbar,
                "inventory" => DropSource::Inventory,
                _ => return None,
            };
            let values = numbers(words, 2)?;
            Some(Order::Drop(DropOrder {
                source,
                slot: u8::try_from(values[0]).ok()?,
                count: u8::try_from(values[1]).ok()?,
            }))
        }
        word if order_word(word) == "close-inventory" => Some(Order::CloseInventory),
        word if word.starts_with("scenarios") && !word[9..].starts_with(char::is_alphanumeric) => {
            Some(Order::Scenarios)
        }
        "teleports" => {
            let mode = words.next()?;
            let mode: String = mode.chars().take_while(char::is_ascii_alphabetic).collect();
            Some(Order::Teleports(match mode.as_str() {
                "follow" => TeleportMode::Follow,
                "ignore" => TeleportMode::Ignore,
                "fake" => TeleportMode::Fake,
                "late" => TeleportMode::Late(u32::try_from(numbers(words, 1)?[0]).ok()?),
                _ => return None,
            }))
        }
        "corrections" => {
            let mode: String = words
                .next()?
                .chars()
                .take_while(char::is_ascii_alphabetic)
                .collect();
            match mode.as_str() {
                "follow" => Some(Order::Corrections(true)),
                "ignore" => Some(Order::Corrections(false)),
                _ => None,
            }
        }
        "offset" => {
            let values = numbers(words, 3)?;
            Some(Order::Offset([values[0], values[1], values[2]]))
        }
        "drift" => {
            let values = numbers(words, 3)?;
            Some(Order::Drift([values[0], values[1], values[2]]))
        }
        "claim-speed" => {
            let mut words = words.peekable();
            if words.peek().is_some_and(|word| word.starts_with("off")) {
                return Some(Order::ClaimSpeed(None));
            }
            let values = numbers(words, 3)?;
            Some(Order::ClaimSpeed(Some([values[0], values[1], values[2]])))
        }
        "walk" => {
            let values = numbers(words.by_ref(), 6)?;
            // The optional pitch step; whatever follows the order otherwise.
            let tilt = words
                .next()
                .and_then(|word| numbers(std::iter::once(word), 1))
                .map_or(0, |tilt| tilt[0]);
            Some(Order::Walk(Walk {
                step: [values[0], values[1], values[2]],
                turn: values[3],
                tilt,
                remaining: u32::try_from(values[4]).ok()?,
                forward: values[5] & 1 != 0,
                grounded: values[5] & 2 != 0,
            }))
        }
        "press" => Some(Order::Press(input_flags(words)?)),
        "hold" => Some(Order::Hold(input_flags(words)?)),
        "use" => {
            let mut words = words.peekable();
            if words.peek().is_none() {
                return Some(Order::UseItem);
            }
            let numbers = numbers(words, 8)?;
            let [x, y, z, face, cx, cy, cz, target] = numbers[..] else {
                return None;
            };
            Some(Order::Use(UseOrder {
                pos: [x as i32, y as i32, z as i32],
                face: u8::try_from(face).ok()?,
                click: [cx as i32, cy as i32, cz as i32],
                target: Some(u32::try_from(target).ok()?),
            }))
        }
        "sign" => {
            let numbers = numbers(words.by_ref(), 4)?;
            let [x, y, z, front] = numbers[..] else {
                return None;
            };
            let hex = words
                .next()?
                .trim_end_matches(|c: char| !c.is_ascii_hexdigit() && c != '-');
            let text = if hex == "-" {
                String::new()
            } else {
                let bytes = (0..hex.len())
                    .step_by(2)
                    .map(|i| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok())
                    .collect::<Option<Vec<u8>>>()?;
                String::from_utf8(bytes).ok()?
            };
            Some(Order::Sign(SignOrder {
                pos: [x as i32, y as i32, z as i32],
                front: front != 0,
                text,
            }))
        }
        word if word.starts_with("use") && !word[3..].starts_with(char::is_alphanumeric) => {
            Some(Order::UseItem)
        }
        word if word.starts_with("quit") && !word[4..].starts_with(char::is_alphanumeric) => {
            Some(Order::Quit)
        }
        "dimension-ack" => dimension::Answer::parse(words.next()?).map(Order::DimensionAck),
        "loading-screen" => switch(words.next()).map(Order::LoadingScreen),
        "dimension-stay" => switch(words.next()).map(Order::DimensionStay),
        "craft" => Some(Order::Craft(CraftOrder::parse(words)?)),
        "enchant" => Some(Order::Enchant(EnchantOrder::parse(words)?)),
        "enchant-take" => {
            let values = numbers(words, 2)?;
            let hotbar = |value: i64| u8::try_from(value).ok().filter(|slot| *slot < 9);
            Some(Order::EnchantTake([hotbar(values[0])?, hotbar(values[1])?]))
        }
        "enchant-put" => {
            let values = numbers(words, 3)?;
            let hotbar = |value: i64| u8::try_from(value).ok().filter(|slot| *slot < 9);
            Some(Order::EnchantPut(EnchantPut {
                item: hotbar(values[0])?,
                lapis: hotbar(values[1])?,
                count: u8::try_from(values[2]).ok()?,
            }))
        }
        "equip-head" | "equip-feet" => Some(Order::Equip {
            slot: u8::try_from(numbers(words, 1)?[0]).ok()?,
            armour: if first == "equip-head" { 0 } else { 3 },
        }),
        _ => None,
    }
}

/// One step of a `--script` file.
#[derive(Debug, Clone, PartialEq)]
enum Step {
    Order(Order),
    /// A slash command, sent as `CommandRequest`.
    Command(String),
    Exit,
}

/// `TICK ORDER` lines, sorted by tick (stable for equal ticks).
fn parse_script(text: &str) -> Result<Vec<(u64, Step)>> {
    let mut steps = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let context = || format!("script line {}: {line}", index + 1);
        let (tick, rest) = line.split_once(char::is_whitespace).with_context(context)?;
        let tick: u64 = tick.parse().with_context(context)?;
        let rest = rest.trim();
        let step = if rest == "exit" {
            Step::Exit
        } else if rest.starts_with('/') {
            Step::Command(rest.to_owned())
        } else {
            Step::Order(parse_order(&format!("bds-sweep:{rest}")).with_context(context)?)
        };
        steps.push((tick, step));
    }
    steps.sort_by_key(|(tick, _)| *tick);
    Ok(steps)
}

/// A slash command from the player, as bds-extractor sends them.
fn command_request(command: &str) -> McpePacket {
    McpePacket::from(CommandRequestPacket {
        command: command.into(),
        origin: CommandOriginData {
            type_: "player".into(),
            ..Default::default()
        },
        is_internal: false,
        version: "latest".into(),
    })
}

/// One input tick as simulated, kept for rewinds.
#[derive(Debug, Clone, Copy)]
struct Frame {
    tick: u64,
    controls: Controls,
    /// A `walk` input: the feet moved by this step instead of the physics.
    step: Option<[f32; 3]>,
    /// The body after this tick's move.
    after: Body,
}

/// Input ticks kept for `CorrectPlayerMovePrediction` rewinds (BDS's
/// default rewind history is 40 ticks).
const HISTORY: usize = 200;

/// The own player's state needed to tick like a vanilla client.
struct Player {
    runtime_id: u64,
    /// The simulated body and the keys held for it.
    body: Body,
    controls: Controls,
    /// Ticks the jump key stays held (`jump` order).
    jump_ticks: u32,
    /// The jump key was held on the last input.
    jump_was_held: bool,
    /// A `glide` order waits for the next input.
    glide: bool,
    /// A teleport arrived: the next input says `HandledTeleport`.
    teleported: bool,
    /// The next input does not move the body (the first after a teleport).
    rest: bool,
    world: world::World,
    /// How dimension changes are answered, and one not answered yet.
    travel: dimension::Travel,
    history: VecDeque<Frame>,
    tick: u64,
    /// Ticks left without input (`Order::Pause`).
    paused: u32,
    /// Extra inputs to send right after the next one (`Order::Burst`).
    burst: u32,
    mining: Option<Mining>,
    /// A block action to send with the next input (abort or release).
    pending: Option<PlayerBlockActionData>,
    /// Raw block actions (`action` orders) for the next input.
    queued_actions: Vec<PlayerBlockActionData>,
    /// Authoritative native main inventory, including hotbar indices 0..8.
    inventory: [Option<CerealizerNetworkItemStackDescriptorSerializedData>; 36],
    selected_slot: u8,
    /// Server-confirmed inventory window (id, type), never a guessed window.
    inventory_window: Option<(u8, u8)>,
    pending_drop: Option<DropOrder>,
    next_request_id: i32,
    /// The network ids of every stack the server named, for `request` orders.
    stacks: requests::Stacks,
    /// The seat the client has, and what it reports of the vehicle.
    riding: vehicle::Riding,
    walk: Option<Walk>,
    /// The block-actor data the server last sent per position.
    actors: HashMap<[i32; 3], Vec<u8>>,
    /// Runtime ids of actors added with a name tag, by name.
    named: HashMap<String, u64>,
    /// An item use packed into the next input (`jab-input`).
    packed_use: Option<ItemUseInventoryTransaction>,
    /// Input flags sent with every input (`hold`) and with the next one
    /// only (`press`).
    held: Vec<EnumsPlayerAuthInputPacketPayloadInputData>,
    pressed: Vec<EnumsPlayerAuthInputPacketPayloadInputData>,
    /// A `quit` order arrived: close the session.
    quit: bool,
    /// Hotbar slot to equip on the head once the inventory opens.
    pending_equip: Option<(u8, u8)>,
    pending_craft: Option<CraftOrder>,
    /// Cost and network id of the offers last shown, in their order.
    offers: Vec<(u8, u32)>,
    /// Stack network ids and amounts of the enchanting table's item and lapis,
    /// as the last `ItemStackResponse` that named them gave them.
    enchant_slots: HashMap<u8, (i32, u8)>,
    /// `CorrectPlayerMovePrediction` packets received.
    corrections: u32,
    /// How server teleports are taken, and one a `Late` client has not
    /// followed yet.
    teleport_mode: TeleportMode,
    pending_teleport: Option<PendingTeleport>,
    /// Corrections are rewound.
    follow_corrections: bool,
    /// The reported position's distance from the body's, and its growth
    /// per input.
    offset: [f32; 3],
    drift: [f32; 3],
    /// The `pos_delta` of every input, instead of the body's.
    claimed_speed: Option<[f32; 3]>,
    /// The movement corpus being played (`--scenarios`).
    scenarios: Option<ScenarioScript>,
    /// The controls of the last input.
    previous_controls: Controls,
    /// The login identity, the origin of the commands this client sends.
    uuid: uuid::Uuid,
    /// Added to the position attacks claim (`claim`).
    claim_offset: [f32; 3],
    /// The hotbar slot attacks name instead of the held one (`claim-slot`).
    claim_slot: Option<u8>,
}

/// How far from its own simulation a scripted scenario reports the player,
/// on every axis: over BDS's acceptance threshold, so BDS's copy is never
/// moved towards the reported position and moves by its own simulation
/// alone. Offsetting only the height is not enough: BDS takes a reported
/// horizontal position within 0.1 of its copy on each horizontal axis even
/// when the height is 3 blocks off.
const SCENARIO_OFFSET: [f32; 3] = [3.0, 3.0, 3.0];

/// The input flags a client with no simulation sends for `controls`, after
/// `previous`: the keys and their edges only.
fn key_flags(
    controls: &Controls,
    previous: &Controls,
    glide: bool,
    teleported: bool,
) -> Vec<EnumsPlayerAuthInputPacketPayloadInputData> {
    use EnumsPlayerAuthInputPacketPayloadInputData as Flag;
    let (forward, strafe) = (controls.forward, controls.strafe);
    let sprinting = controls.sprint && forward > 0.0 && !controls.sneak;
    let was_sprinting = previous.sprint && previous.forward > 0.0 && !previous.sneak;
    [
        (forward > 0.0, Flag::Up),
        (forward < 0.0, Flag::Down),
        (strafe > 0.0, Flag::Left),
        (strafe < 0.0, Flag::Right),
        (forward > 0.0 && strafe > 0.0, Flag::UpLeft),
        (forward > 0.0 && strafe < 0.0, Flag::UpRight),
        (forward < 0.0 && strafe > 0.0, Flag::DownLeft),
        (forward < 0.0 && strafe < 0.0, Flag::DownRight),
        (controls.sprint, Flag::SprintDown),
        (sprinting, Flag::Sprinting),
        (sprinting && !was_sprinting, Flag::StartSprinting),
        (!sprinting && was_sprinting, Flag::StopSprinting),
        (controls.sneak, Flag::SneakDown),
        (controls.sneak, Flag::SneakCurrentRaw),
        (controls.sneak, Flag::Sneaking),
        (controls.sneak && !previous.sneak, Flag::StartSneaking),
        (controls.sneak && !previous.sneak, Flag::SneakPressedRaw),
        (!controls.sneak && previous.sneak, Flag::StopSneaking),
        (!controls.sneak && previous.sneak, Flag::SneakReleasedRaw),
        (glide, Flag::StartGliding),
        (controls.jump, Flag::JumpDown),
        (controls.jump, Flag::Jumping),
        (controls.jump, Flag::JumpCurrentRaw),
        (controls.jump && !previous.jump, Flag::JumpPressedRaw),
        (!controls.jump && previous.jump, Flag::JumpReleasedRaw),
        (controls.jump && !previous.jump, Flag::StartJumping),
        (teleported, Flag::HandledTeleport),
    ]
    .into_iter()
    .filter_map(|(on, flag)| on.then_some(flag))
    .collect()
}
/// Idle inputs between a scenario's last input and the next setup.
const SCENARIO_LEAD: u32 = 3;
/// Inputs to wait after a scenario's setup commands for their blocks.
const SCENARIO_SETTLE: u32 = 20;
/// Where the player waits while a scenario is built.
const LOBBY: &str = "/tp @s -14.5 100 10.5 0 0";

/// The movement corpus as the scripted client plays it, one scenario after
/// the other: build it from the lobby, teleport to the start, and from the
/// second input after the teleport (BDS rests the first) play its inputs.
struct ScenarioScript {
    scenarios: Vec<scenario::Scenario>,
    /// The highest block of any scenario's area.
    top: i32,
    /// The reported position's offset while a scenario plays.
    offset: [f32; 3],
    flags: FlagSource,
    next: usize,
    stage: Stage,
    runs: Vec<scenario::ScenarioRun>,
    log: Option<PathBuf>,
}

enum Stage {
    /// Waiting for the `scenarios` order.
    Waiting,
    /// One command per input, then `settle` inputs for the blocks.
    Setup {
        /// Idle inputs before the first command: BDS may run a command
        /// before it simulates an input that arrived in the same tick, so a
        /// lobby teleport right after a scenario's last input could move the
        /// player before that input's move.
        lead: u32,
        commands: VecDeque<String>,
        settle: u32,
    },
    /// The start teleport was sent `waited` inputs ago.
    Teleport { waited: u32 },
    /// Teleported: the scenario's first input is input `first`.
    Arrived { first: u64 },
    Play {
        first: u64,
        inputs: Vec<scenario::TickInput>,
    },
    /// All played; quit after `linger` idle inputs (BDS relays the last
    /// scenario input only if the player is still there).
    Done { linger: u32 },
}

/// What the script does with one input.
#[derive(Default)]
struct ScenarioTick {
    /// A scenario input: play it, reporting the far position.
    input: Option<scenario::TickInput>,
    /// Where its derived flags come from.
    flags: Option<FlagSource>,
    /// Commands to send after the input.
    commands: Vec<String>,
    /// Input flags to add to the input.
    press: Vec<EnumsPlayerAuthInputPacketPayloadInputData>,
    /// Turn to this yaw and pitch from the next input on.
    look: Option<(f32, f32)>,
    /// Press the forward key for this idle input.
    nudge: bool,
}

impl ScenarioScript {
    fn load(
        path: &std::path::Path,
        log: Option<PathBuf>,
        offset: [f32; 3],
        flags: FlagSource,
    ) -> Result<Self> {
        let text =
            std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
        let corpus = scenario::Corpus::parse(&text)?;
        Ok(Self {
            top: corpus.top(),
            scenarios: corpus.scenarios,
            offset,
            flags,
            next: 0,
            stage: Stage::Waiting,
            runs: Vec::new(),
            log,
        })
    }

    fn start(&mut self) -> Result<()> {
        ensure!(
            matches!(self.stage, Stage::Waiting),
            "the scenarios already started"
        );
        self.setup_next()
    }

    /// Build the next scenario, or finish.
    fn setup_next(&mut self) -> Result<()> {
        let Some(scenario) = self.scenarios.get(self.next) else {
            self.stage = Stage::Done { linger: 20 };
            if let Some(log) = &self.log {
                std::fs::write(log, serde_json::to_string_pretty(&self.runs)? + "\n")
                    .with_context(|| format!("writing {}", log.display()))?;
            }
            info!(scenarios = self.runs.len(), "scenarios done");
            return Ok(());
        };
        let mut commands = VecDeque::from([LOBBY.to_owned()]);
        commands.extend(scenario.setup_commands(self.top)?);
        info!(scenario = scenario.name, "setting up");
        self.stage = Stage::Setup {
            lead: SCENARIO_LEAD,
            commands,
            settle: scenario.settle.unwrap_or(SCENARIO_SETTLE),
        };
        Ok(())
    }

    fn done(&self) -> bool {
        matches!(self.stage, Stage::Done { linger: 0 })
    }

    /// A teleport of this player after input `tick`.
    fn teleported(&mut self, tick: u64) {
        if let Stage::Teleport { .. } = self.stage {
            // BDS rests the input after the teleport and simulates the next.
            self.stage = Stage::Arrived { first: tick + 2 };
        }
    }

    /// The script's part of input `tick`.
    fn tick(&mut self, tick: u64, runtime_id: u64) -> Result<ScenarioTick> {
        let mut out = ScenarioTick::default();
        match &mut self.stage {
            Stage::Waiting => {}
            Stage::Done { linger } => *linger = linger.saturating_sub(1),
            Stage::Setup {
                lead,
                commands,
                settle,
            } => {
                if *lead > 0 {
                    *lead -= 1;
                } else if let Some(command) = commands.pop_front() {
                    out.commands.push(command);
                } else if *settle > 0 {
                    // One step in new gear: a standing player keeps the speed
                    // Soul Speed gave it, whatever it wears by now
                    // (`ss_taken_off_standing`).
                    let geared = |scenario: &scenario::Scenario| !scenario.start.gear.is_empty();
                    out.nudge = *settle == SCENARIO_SETTLE && self.scenarios.iter().any(geared);
                    *settle -= 1;
                } else {
                    let scenario = &self.scenarios[self.next];
                    out.commands.push(scenario.start_command());
                    // Inputs sent before the teleport arrives already face the
                    // start's way, as the scenario's first inputs must.
                    out.look = Some((scenario.start.yaw, scenario.start.pitch));
                    self.stage = Stage::Teleport { waited: 0 };
                }
            }
            Stage::Teleport { waited } => {
                *waited += 1;
                ensure!(*waited < 100, "no teleport to the scenario start");
            }
            Stage::Arrived { first } => {
                // Inputs already on their way when the teleport arrived went
                // out idle; every scenario starts with idle inputs for them.
                if tick >= *first {
                    let first = *first;
                    let scenario = &self.scenarios[self.next];
                    // BDS stalled over a big fill: the inputs meant to do
                    // something went out idle, so the scene is built again.
                    let late = u32::try_from(tick - first)?;
                    let missed = |event: &scenario::Event| event.after <= late;
                    if late >= scenario.inputs[0].ticks || scenario.events.iter().any(missed) {
                        warn!(scenario = scenario.name, late, "arrived too late, again");
                        return self.setup_next().map(|()| out);
                    }
                    info!(scenario = scenario.name, first, tick, "playing");
                    self.runs.push(scenario::ScenarioRun {
                        name: scenario.name.clone(),
                        runtime_id,
                        first_input: first,
                        ticks: scenario.ticks(),
                    });
                    self.stage = Stage::Play {
                        first,
                        inputs: scenario.tick_inputs(),
                    };
                    return self.tick(tick, runtime_id);
                }
            }
            Stage::Play { first, inputs } => {
                let index = usize::try_from(tick - *first)?;
                out.input = Some(inputs[index]);
                let number = u32::try_from(index + 1)?;
                let last = index + 1 == inputs.len();
                let scenario = &self.scenarios[self.next];
                out.flags = Some(scenario.flags.unwrap_or(self.flags));
                out.commands
                    .extend(scenario.commands_after(number).map(str::to_owned));
                for name in scenario.pressed_after(number - 1) {
                    out.press.push(
                        input_flag(name).with_context(|| format!("unknown input flag {name}"))?,
                    );
                }
                if last {
                    self.next += 1;
                    self.setup_next()?;
                }
            }
        }
        Ok(out)
    }
}

/// The input flags a vanilla client sets for this tick's keys and move.
fn movement_flags(
    controls: &Controls,
    body: &Body,
    changes: &Changes,
    jump_was_held: bool,
    teleported: bool,
) -> Vec<EnumsPlayerAuthInputPacketPayloadInputData> {
    use EnumsPlayerAuthInputPacketPayloadInputData as Flag;
    let (forward, strafe) = (controls.forward, controls.strafe);
    [
        (forward > 0.0, Flag::Up),
        (forward < 0.0, Flag::Down),
        (strafe > 0.0, Flag::Left),
        (strafe < 0.0, Flag::Right),
        (forward > 0.0 && strafe > 0.0, Flag::UpLeft),
        (forward > 0.0 && strafe < 0.0, Flag::UpRight),
        (forward < 0.0 && strafe > 0.0, Flag::DownLeft),
        (forward < 0.0 && strafe < 0.0, Flag::DownRight),
        (controls.sprint, Flag::SprintDown),
        (body.sprinting, Flag::Sprinting),
        (changes.started_sprinting, Flag::StartSprinting),
        (changes.stopped_sprinting, Flag::StopSprinting),
        (controls.sneak, Flag::SneakDown),
        (controls.sneak, Flag::SneakCurrentRaw),
        (body.sneaking, Flag::Sneaking),
        (changes.started_sneaking, Flag::StartSneaking),
        (changes.started_sneaking, Flag::SneakPressedRaw),
        (changes.stopped_sneaking, Flag::StopSneaking),
        (changes.stopped_sneaking, Flag::SneakReleasedRaw),
        (changes.started_swimming, Flag::StartSwimming),
        (changes.stopped_swimming, Flag::StopSwimming),
        (changes.started_gliding, Flag::StartGliding),
        (changes.stopped_gliding, Flag::StopGliding),
        (controls.jump, Flag::JumpDown),
        (controls.jump, Flag::Jumping),
        (controls.jump, Flag::JumpCurrentRaw),
        (controls.jump && !jump_was_held, Flag::JumpPressedRaw),
        (!controls.jump && jump_was_held, Flag::JumpReleasedRaw),
        (changes.jumped, Flag::StartJumping),
        (body.vertical_collision, Flag::VerticalCollision),
        (body.horizontal_collision, Flag::HorizontalCollision),
        (teleported, Flag::HandledTeleport),
    ]
    .into_iter()
    .filter_map(|(on, flag)| on.then_some(flag))
    .collect()
}

fn block_action(action: EnumsPlayerActionType, mining: &Mining) -> PlayerBlockActionData {
    PlayerBlockActionData {
        player_action_type: action,
        position: BlockPos {
            x: mining.pos[0],
            y: mining.pos[1],
            z: mining.pos[2],
        },
        facing: mining.face,
    }
}

impl Player {
    fn new(runtime_id: u64, position: Vec3, rotation: Vec2, uuid: uuid::Uuid) -> Self {
        let mut body = Body::at([0.0; 3]);
        body.feet = body.feet_from_network([position.x, position.y, position.z]);
        Self {
            runtime_id,
            body,
            controls: Controls {
                pitch: rotation.x,
                yaw: rotation.y,
                ..Default::default()
            },
            jump_ticks: 0,
            jump_was_held: false,
            glide: false,
            teleported: false,
            rest: false,
            world: world::World::default(),
            travel: dimension::Travel::default(),
            history: VecDeque::new(),
            tick: 0,
            paused: 0,
            burst: 0,
            mining: None,
            pending: None,
            queued_actions: Vec::new(),
            inventory: std::array::from_fn(|_| None),
            selected_slot: 0,
            inventory_window: None,
            pending_drop: None,
            next_request_id: -1,
            walk: None,
            actors: HashMap::new(),
            named: HashMap::new(),
            stacks: requests::Stacks::default(),
            riding: vehicle::Riding::new(0),
            packed_use: None,
            held: Vec::new(),
            pressed: Vec::new(),
            quit: false,
            pending_equip: None,
            pending_craft: None,
            offers: Vec::new(),
            enchant_slots: HashMap::new(),
            corrections: 0,
            teleport_mode: TeleportMode::Follow,
            pending_teleport: None,
            follow_corrections: true,
            offset: [0.0; 3],
            drift: [0.0; 3],
            claimed_speed: None,
            scenarios: None,
            previous_controls: Controls::default(),
            uuid,
            claim_offset: [0.0; 3],
            claim_slot: None,
        }
    }

    /// A command this player runs (`CommandRequest`).
    fn command(&self, text: String) -> McpePacket {
        McpePacket::from(CommandRequestPacket {
            command: text.into(),
            origin: CommandOriginData {
                type_: "player".into(),
                uuid: self.uuid,
                ..Default::default()
            },
            is_internal: false,
            version: "latest".into(),
        })
    }

    /// The wire position (the eyes of a standing player), moved by the
    /// `offset` order.
    fn position(&self) -> Vec3 {
        let [x, y, z] = self.body.network_position();
        Vec3 {
            x: x + self.offset[0],
            y: y + self.offset[1],
            z: z + self.offset[2],
        }
    }

    /// Put the body where the server says, at rest.
    fn place(&mut self, position: &Vec3, on_ground: bool) {
        self.body.feet = self
            .body
            .feet_from_network([position.x, position.y, position.z]);
        self.body.velocity = [0.0; 3];
        self.body.on_ground = on_ground;
        self.history.clear();
    }

    /// The block actions of this tick's input, advancing the mining order.
    fn block_actions(&mut self) -> Vec<PlayerBlockActionData> {
        let mut actions: Vec<_> = self.pending.take().into_iter().collect();
        actions.append(&mut self.queued_actions);
        if let Some(mining) = &mut self.mining {
            let action = if mining.elapsed == 0 {
                EnumsPlayerActionType::StartDestroyBlock
            } else if mining.predict_after != 0 && mining.elapsed >= mining.predict_after {
                EnumsPlayerActionType::PredictDestroyBlock
            } else {
                EnumsPlayerActionType::ContinueDestroyBlock
            };
            actions.push(block_action(action, mining));
            mining.elapsed += 1;
            if action == EnumsPlayerActionType::PredictDestroyBlock {
                self.mining = None;
            }
        }
        actions
    }

    /// Applies an order; returns packets to send right away.
    fn order(&mut self, order: Order) -> Result<Vec<McpePacket>> {
        match order {
            Order::Mine(mining) => self.mining = Some(mining),
            Order::Stop => {
                if let Some(mining) = self.mining.take() {
                    self.pending = Some(block_action(
                        EnumsPlayerActionType::AbortDestroyBlock,
                        &mining,
                    ));
                }
            }
            Order::Release => {
                if self.mining.take().is_some() {
                    self.pending = Some(PlayerBlockActionData {
                        player_action_type: EnumsPlayerActionType::StopDestroyBlock,
                        position: BlockPos::default(),
                        facing: 0,
                    });
                }
            }
            Order::Pause(ticks) => self.paused = ticks,
            Order::Action(action, pos, face) => self.queued_actions.push(PlayerBlockActionData {
                player_action_type: action,
                position: BlockPos {
                    x: pos[0],
                    y: pos[1],
                    z: pos[2],
                },
                facing: face,
            }),
            Order::Burst(inputs) => self.burst = inputs,
            Order::AttackNamed(name) => {
                let target = *self
                    .named
                    .get(&name)
                    .with_context(|| format!("no actor named {name} has been added"))?;
                return Ok(vec![self.attack(target)]);
            }
            Order::InteractNamed(name) => {
                let target = *self
                    .named
                    .get(&name)
                    .with_context(|| format!("no actor named {name} has been added"))?;
                return Ok(vec![self.use_on_actor(
                    target,
                    EnumsItemUseOnActorInventoryTransactionActionType::Interact,
                )]);
            }
            Order::Request(order) => {
                let mut next = self.next_request_id;
                let built = order.build(&self.stacks, || {
                    let id = next;
                    next = id.checked_sub(2).context("stack request ID exhausted")?;
                    Ok(id)
                });
                // One that names what the client does not have, as an offer of
                // a screen that is not open, cannot be sent at all.
                let built = match built {
                    Ok(built) => built,
                    Err(why) => {
                        warn!("a stack request is left out: {why:#}");
                        return Ok(Vec::new());
                    }
                };
                self.next_request_id = next;
                info!(ids = ?built.iter().map(|it| it.id).collect::<Vec<_>>(), "stack requests");
                let requests = built
                    .into_iter()
                    .map(|built| ItemStackRequestPacketDataRequestData {
                        client_request_id: TypedClientNetIdstructItemStackRequestIdTagint32T0 {
                            id: built.id,
                        },
                        actions: built.actions,
                        strings_to_filter: built.names.into_iter().map(Into::into).collect(),
                        ..Default::default()
                    })
                    .collect();
                return Ok(vec![McpePacket::from(ItemStackRequestPacket { requests })]);
            }
            Order::Command(command) => return Ok(vec![command_request(&command)]),
            Order::OpenInventory => return Ok(vec![self.open_inventory()]),
            Order::OldSwap { slots, honest } => {
                return Ok(vec![McpePacket::from(self.old_swap(slots, honest))]);
            }
            Order::Ride(order) => self.riding.order(order),
            Order::Pick([x, y, z], with_data) => {
                return Ok(vec![McpePacket::from(BlockPickRequestPacket {
                    position: BlockPos { x, y, z },
                    with_data,
                    max_slots: 9,
                })]);
            }
            Order::Dismount => {
                return Ok(vec![McpePacket::from(InteractPacket {
                    action: EnumsInteractPacketPayloadAction::StopRiding,
                    target_runtime_id: ActorRuntimeId {
                        actor_runtime_id: self.runtime_id,
                    },
                    position: None,
                })]);
            }
            Order::Permissions {
                target,
                level,
                flags,
            } => {
                return Ok(vec![McpePacket::from(RequestPermissionsPacket {
                    target_player_ids_raw_id: target,
                    player_permission_level: level,
                    custom_permission_flags: flags,
                })]);
            }
            Order::Jab => {
                return Ok(vec![self.use_item(
                    EnumsItemUseInventoryTransactionActionType::UseAsAttack,
                )]);
            }
            Order::JabInput => {
                self.packed_use =
                    Some(self.item_use(EnumsItemUseInventoryTransactionActionType::UseAsAttack));
            }
            Order::Swing => {
                self.pressed
                    .push(EnumsPlayerAuthInputPacketPayloadInputData::MissedSwing);
                return Ok(vec![self.animate_swing()]);
            }
            Order::Animate => return Ok(vec![self.animate_swing()]),
            Order::SubChunks {
                dimension,
                center,
                copies,
                entries,
            } => {
                self.world.expect_refusals();
                let dimension = dimension.unwrap_or(self.world.dimension());
                let request = McpePacket::from(subchunk_flood(dimension, center, entries));
                return Ok(vec![request; copies as usize]);
            }
            Order::DimensionAck(answer) => self.travel.answer = answer,
            Order::LoadingScreen(on) => self.travel.screens = on,
            Order::Screen(start) => {
                return Ok(vec![dimension::screen(start, self.travel.pending_screen())]);
            }
            Order::DimensionStay(on) => {
                self.travel.stay = on;
                self.teleport_mode = if on {
                    TeleportMode::Ignore
                } else {
                    TeleportMode::Follow
                };
            }
            Order::DimensionDone => {
                let ack = self.action(EnumsPlayerActionType::ChangeDimensionAck);
                return Ok(self.travel.finish(ack));
            }
            Order::CreditsDone => {
                return Ok(vec![McpePacket::from(ShowCreditsPacket {
                    player_runtime_id: ActorRuntimeId {
                        actor_runtime_id: self.runtime_id,
                    },
                    // Finished; the server's own packet says 0, start.
                    credits_state: 1,
                })]);
            }
            Order::MissedSwing => self
                .pressed
                .push(EnumsPlayerAuthInputPacketPayloadInputData::MissedSwing),
            Order::ReleaseItem => {
                return Ok(vec![self.release_item(
                    EnumsItemReleaseInventoryTransactionActionType::Release,
                )]);
            }
            Order::StopSleeping => {
                return Ok(vec![self.action(EnumsPlayerActionType::StopSleeping)]);
            }
            Order::Consume => {
                return Ok(vec![self.release_item(
                    EnumsItemReleaseInventoryTransactionActionType::Use,
                )]);
            }
            Order::Select(slot) => {
                self.selected_slot = slot;
                return Ok(vec![McpePacket::from(MobEquipmentPacket {
                    target_runtime_id: ActorRuntimeId {
                        actor_runtime_id: self.runtime_id,
                    },
                    item: self.held_stack(),
                    slot,
                    selected_slot: slot,
                    container_id: 0,
                })]);
            }
            Order::HeldFlags(flags) => self.held = flags,
            Order::Use(order) => return Ok(vec![self.use_on_block(order)?]),
            Order::Sign(order) => return Ok(self.edit_sign(&order).into_iter().collect()),
            Order::Attack(target) => {
                return Ok(vec![self.attack(target)]);
            }
            Order::Interact(target) => {
                return Ok(vec![self.use_on_actor(
                    target,
                    EnumsItemUseOnActorInventoryTransactionActionType::Interact,
                )]);
            }
            Order::Drop(drop) => return self.drop_order(drop),
            Order::Walk(walk) => self.walk = Some(walk),
            Order::Teleports(mode) => self.teleport_mode = mode,
            Order::Corrections(follow) => self.follow_corrections = follow,
            Order::Offset(offset) => {
                self.offset = offset.map(|v| v as f32 / 1000.0);
                self.drift = [0.0; 3];
            }
            Order::Drift(drift) => self.drift = drift.map(|v| v as f32 / 1000.0),
            Order::ClaimSpeed(claimed) => {
                self.claimed_speed = claimed.map(|speed| speed.map(|v| v as f32 / 1000.0));
            }
            Order::Scenarios => {
                let script = self
                    .scenarios
                    .as_mut()
                    .context("the scenarios order needs --scenarios")?;
                script.start()?;
            }
            Order::CloseInventory => {
                ensure!(
                    self.pending_drop.is_none(),
                    "inventory open still pending for a drop"
                );
                return Ok(self.close_inventory().into_iter().collect());
            }
            Order::Press(flags) => self.pressed.extend(flags),
            Order::Hold(flags) => {
                for flag in flags {
                    if !self.held.contains(&flag) {
                        self.held.push(flag);
                    }
                }
            }
            Order::Move { forward, strafe } => {
                self.controls.forward = forward;
                self.controls.strafe = strafe;
            }
            Order::Look { yaw, pitch } => {
                self.controls.yaw = yaw;
                self.controls.pitch = pitch;
            }
            Order::Sprint(on) => self.controls.sprint = on,
            Order::Sneak(on) => self.controls.sneak = on,
            Order::Jump(ticks) => self.jump_ticks = ticks,
            Order::Glide => {
                // A vanilla client opens the elytra on a jump press in the air.
                self.glide = true;
                self.jump_ticks = self.jump_ticks.max(1);
            }
            Order::ReleaseFlags(flags) => self.held.retain(|flag| !flags.contains(flag)),
            Order::UseItem => {
                self.pressed
                    .push(EnumsPlayerAuthInputPacketPayloadInputData::StartUsingItem);
                return Ok(vec![
                    self.use_item(EnumsItemUseInventoryTransactionActionType::Use),
                ]);
            }
            Order::Claim(offset) => self.claim_offset = offset,
            Order::ClaimSlot(slot) => self.claim_slot = slot,
            Order::Resync => {
                return Ok(vec![McpePacket::from(InventoryTransactionPacket {
                    transaction: InventoryTransactionPacketTransaction::InventoryMismatchData(
                        Default::default(),
                    ),
                    ..Default::default()
                })]);
            }
            Order::Quit => self.quit = true,
            Order::Craft(craft) => {
                ensure!(
                    self.inventory_window.is_none(),
                    "the inventory is open already"
                );
                self.pending_craft = Some(craft);
                return Ok(vec![McpePacket::from(InteractPacket {
                    action: EnumsInteractPacketPayloadAction::OpenInventory,
                    target_runtime_id: ActorRuntimeId {
                        actor_runtime_id: self.runtime_id,
                    },
                    ..Default::default()
                })]);
            }
            Order::EnchantPut(put) => return Ok(vec![self.enchant_put_request(put)?]),
            Order::EnchantTake(to) => {
                return Ok(self.enchant_take_request(to)?.into_iter().collect());
            }
            Order::Enchant(order) => {
                // Without offers there is nothing to ask for: BDS may have
                // refused the item, which is an answer too.
                return match self.enchant_request(order) {
                    Ok(request) => Ok(vec![request]),
                    Err(error) => {
                        warn!("no enchantment asked for: {error:#}");
                        Ok(Vec::new())
                    }
                };
            }
            Order::Equip { slot, armour } => {
                if self.inventory_window.is_some() {
                    return Ok(vec![self.equip_request(slot, armour)?]);
                }
                self.pending_equip = Some((slot, armour));
                return Ok(vec![McpePacket::from(InteractPacket {
                    action: EnumsInteractPacketPayloadAction::OpenInventory,
                    target_runtime_id: ActorRuntimeId {
                        actor_runtime_id: self.runtime_id,
                    },
                    ..Default::default()
                })]);
            }
        }
        Ok(Vec::new())
    }

    /// The stack in the selected hotbar slot, as the server last sent it.
    fn held_stack(&self) -> CerealizerNetworkItemStackDescriptorSerializedData {
        self.inventory[usize::from(self.selected_slot)]
            .clone()
            .unwrap_or_default()
    }

    /// `InventoryTransaction` item use in the air with the held stack
    /// (`Use`, or `UseAsAttack` for a jab).
    fn use_item(&self, action_type: EnumsItemUseInventoryTransactionActionType) -> McpePacket {
        McpePacket::from(InventoryTransactionPacket {
            transaction: InventoryTransactionPacketTransaction::ItemUseInventoryTransaction(
                Box::new(self.item_use(action_type)),
            ),
            ..Default::default()
        })
    }

    /// The item-use transaction of [`Player::use_item`].
    fn item_use(
        &self,
        action_type: EnumsItemUseInventoryTransactionActionType,
    ) -> ItemUseInventoryTransaction {
        ItemUseInventoryTransaction {
            action_type,
            trigger_type: EnumsItemUseInventoryTransactionTriggerType::PlayerInput,
            face: 255,
            slot: i32::from(self.selected_slot),
            hand: EnumsHandSlot::Mainhand,
            item: self.held_stack(),
            from_position: self.position(),
            client_interact_prediction: EnumsItemUseInventoryTransactionPredictedResult::Success,
            client_cooldown_state: EnumsItemUseInventoryTransactionClientCooldownState::Off,
            ..Default::default()
        }
    }

    /// `InventoryTransaction` item release with the held stack.
    fn release_item(
        &self,
        action_type: EnumsItemReleaseInventoryTransactionActionType,
    ) -> McpePacket {
        McpePacket::from(InventoryTransactionPacket {
            transaction: InventoryTransactionPacketTransaction::ItemReleaseInventoryTransaction(
                ItemReleaseInventoryTransaction {
                    actions: Default::default(),
                    action_type,
                    slot: i32::from(self.selected_slot),
                    item: self.held_stack(),
                    from_position: self.position(),
                    hand: EnumsHandSlot::Mainhand,
                },
            ),
            ..Default::default()
        })
    }

    /// The `Animate` arm swing of an attack.
    fn animate_swing(&self) -> McpePacket {
        McpePacket::from(AnimatePacket {
            action: EnumsAnimatePacketPayloadAction::Swing,
            target_actor_runtime_id: ActorRuntimeId {
                actor_runtime_id: self.runtime_id,
            },
            data: 0.0,
            swing_source: Some("attack".into()),
            hand: EnumsHandSlot::Mainhand,
        })
    }

    /// `InventoryTransaction` use-item-on-actor `Attack` with the held slot
    /// ([`Self::use_on_actor`]).
    fn attack(&self, target: u64) -> McpePacket {
        self.use_on_actor(
            target,
            EnumsItemUseOnActorInventoryTransactionActionType::Attack,
        )
    }

    /// `InventoryTransaction` use-item-on-actor (`Attack` or `Interact`)
    /// with the held slot, claiming the client's position (moved by any
    /// `claim` offset; a `claim_slot` names another slot).
    fn use_on_actor(
        &self,
        target: u64,
        action_type: EnumsItemUseOnActorInventoryTransactionActionType,
    ) -> McpePacket {
        let mut from = self.position();
        from.x += self.claim_offset[0];
        from.y += self.claim_offset[1];
        from.z += self.claim_offset[2];
        let slot = self.claim_slot.unwrap_or(self.selected_slot);
        McpePacket::from(InventoryTransactionPacket {
            transaction: InventoryTransactionPacketTransaction::ItemUseOnActorInventoryTransaction(
                ItemUseOnActorInventoryTransaction {
                    runtime_id: ActorRuntimeId {
                        actor_runtime_id: target,
                    },
                    action_type,
                    slot: i32::from(slot),
                    item: self.inventory[usize::from(slot)]
                        .clone()
                        .unwrap_or_default(),
                    from_position: from,
                    ..Default::default()
                },
            ),
            ..Default::default()
        })
    }

    /// `InventoryTransaction` item use `Place` with the selected hotbar
    /// stack, as a vanilla client sends when it places a block.
    fn use_on_block(&self, order: UseOrder) -> Result<McpePacket> {
        let [cx, cy, cz] = order.click.map(|v| v as f32 / 1000.0);
        let target = match order.target {
            Some(target) => target,
            None => self
                .world
                .block(order.pos)
                .with_context(|| format!("the block at {:?} has not been sent", order.pos))?
                .network_hash(),
        };
        Ok(McpePacket::from(InventoryTransactionPacket {
            transaction: InventoryTransactionPacketTransaction::ItemUseInventoryTransaction(
                Box::new(ItemUseInventoryTransaction {
                    action_type: EnumsItemUseInventoryTransactionActionType::Place,
                    trigger_type: EnumsItemUseInventoryTransactionTriggerType::PlayerInput,
                    position: BlockPos {
                        x: order.pos[0],
                        y: order.pos[1],
                        z: order.pos[2],
                    },
                    face: order.face,
                    slot: i32::from(self.selected_slot),
                    hand: EnumsHandSlot::Mainhand,
                    item: self.held_stack(),
                    from_position: self.position(),
                    click_position: Vec3 {
                        x: cx,
                        y: cy,
                        z: cz,
                    },
                    target_block_id: target,
                    client_interact_prediction:
                        EnumsItemUseInventoryTransactionPredictedResult::Success,
                    client_cooldown_state: EnumsItemUseInventoryTransactionClientCooldownState::Off,
                    ..Default::default()
                }),
            ),
            ..Default::default()
        }))
    }

    /// The sign's block-actor data as the server last sent it, with the
    /// `Text` of the edited side replaced. `None` (logged) when the server
    /// never sent data for that position.
    fn edit_sign(&self, order: &SignOrder) -> Option<McpePacket> {
        let Some(data) = self.actors.get(&order.pos) else {
            warn!("no block-actor data for the sign at {:?}", order.pos);
            return None;
        };
        let (name, mut tag) = match nbt::read(data) {
            Ok(read) => read,
            Err(error) => {
                warn!("unreadable sign data at {:?}: {error}", order.pos);
                return None;
            }
        };
        let side = if order.front { "FrontText" } else { "BackText" };
        let Some(text) = tag.get_mut(side).and_then(|side| side.get_mut("Text")) else {
            warn!("sign data at {:?} has no {side}.Text", order.pos);
            return None;
        };
        *text = nbt::Tag::String(order.text.clone());
        Some(McpePacket::from(BlockActorDataPacket {
            block_position: BlockPos {
                x: order.pos[0],
                y: order.pos[1],
                z: order.pos[2],
            },
            actor_data_tags: jolyne::valentine::bedrock::codec::Nbt(nbt::write(&name, &tag).into()),
        }))
    }

    fn drop_stack(
        &self,
        drop: DropOrder,
    ) -> Result<&CerealizerNetworkItemStackDescriptorSerializedData> {
        let limit = match drop.source {
            DropSource::Hotbar => 9,
            DropSource::Inventory => 36,
        };
        ensure!(
            drop.slot < limit,
            "drop {:?} slot {} out of range",
            drop.source,
            drop.slot
        );
        let stack = self.inventory[usize::from(drop.slot)]
            .as_ref()
            .with_context(|| format!("drop slot {} has not been synchronized", drop.slot))?;
        ensure!(
            stack.id != 0 && stack.stacksize > 0,
            "drop slot {} is empty",
            drop.slot
        );
        ensure!(
            drop.count > 0 && u16::from(drop.count) <= stack.stacksize,
            "drop count {} exceeds slot {} stack size {} or is zero",
            drop.count,
            drop.slot,
            stack.stacksize
        );
        ensure!(
            stack.net_id_variant.is_some_and(|id| id > 0),
            "drop slot {} has no authoritative positive stack net ID",
            drop.slot
        );
        Ok(stack)
    }

    fn close_inventory(&mut self) -> Option<McpePacket> {
        self.inventory_window
            .take()
            .map(|(container_id, container_type)| {
                McpePacket::from(ContainerClosePacket {
                    container_id,
                    container_type,
                    server_initiated_close: false,
                })
            })
    }

    fn drop_order(&mut self, drop: DropOrder) -> Result<Vec<McpePacket>> {
        ensure!(
            self.pending_drop.is_none(),
            "another drop is waiting for ContainerOpen"
        );
        self.drop_stack(drop)?;
        let mut packets = Vec::new();
        match drop.source {
            DropSource::Hotbar => {
                packets.extend(self.close_inventory());
                if self.selected_slot != drop.slot {
                    packets.push(McpePacket::from(MobEquipmentPacket {
                        target_runtime_id: ActorRuntimeId {
                            actor_runtime_id: self.runtime_id,
                        },
                        item: self.drop_stack(drop)?.clone(),
                        slot: drop.slot,
                        selected_slot: drop.slot,
                        container_id: 0,
                    }));
                    self.selected_slot = drop.slot;
                }
                packets.push(self.drop_request(drop)?);
            }
            DropSource::Inventory if self.inventory_window.is_some() => {
                packets.push(self.drop_request(drop)?);
            }
            DropSource::Inventory => {
                self.pending_drop = Some(drop);
                packets.push(McpePacket::from(InteractPacket {
                    action: EnumsInteractPacketPayloadAction::OpenInventory,
                    target_runtime_id: ActorRuntimeId {
                        actor_runtime_id: self.runtime_id,
                    },
                    ..Default::default()
                }));
            }
        }
        Ok(packets)
    }

    fn drop_request(&mut self, drop: DropOrder) -> Result<McpePacket> {
        let net_id_variant = self
            .drop_stack(drop)?
            .net_id_variant
            .context("missing stack net ID")?;
        let request_id = self.next_request_id;
        self.next_request_id = request_id
            .checked_sub(2)
            .context("stack request ID exhausted")?;
        info!(
            ?drop,
            request_id, net_id_variant, "sending directional player drop"
        );
        Ok(McpePacket::from(ItemStackRequestPacket {
            requests: vec![ItemStackRequestPacketDataRequestData {
                client_request_id: TypedClientNetIdstructItemStackRequestIdTagint32T0 {
                    id: request_id,
                },
                actions: vec![
                    ItemStackRequestPacketDataRequestDataActionsItem::DropActionData(
                        ItemStackRequestCerealDropActionData {
                            actiontype: EnumsItemStackRequestActionType::Drop,
                            amount: drop.count,
                            source: ItemStackRequestCerealSlotInfoData {
                                fullcontainername: FullContainerName {
                                    container_name: match drop.source {
                                        DropSource::Hotbar => {
                                            EnumsContainerEnumName::HotbarContainer
                                        }
                                        DropSource::Inventory => {
                                            EnumsContainerEnumName::InventoryContainer
                                        }
                                    },
                                    dynamic_id: None,
                                },
                                slot: drop.slot,
                                net_id_variant,
                            },
                            randomly: false,
                        },
                    ),
                ],
                ..Default::default()
            }],
        }))
    }

    /// `ItemStackRequest`: place one item of hotbar `slot` in armour slot
    /// `armour` (0 head, 3 feet).
    fn equip_request(&mut self, slot: u8, armour: u8) -> Result<McpePacket> {
        let net_id_variant = self
            .inventory
            .get(usize::from(slot))
            .and_then(|stack| stack.as_ref())
            .and_then(|stack| stack.net_id_variant)
            .with_context(|| format!("hotbar slot {slot} has no synchronized stack"))?;
        let request_id = self.next_request_id;
        self.next_request_id = request_id
            .checked_sub(2)
            .context("stack request ID exhausted")?;
        info!(
            slot,
            armour, request_id, net_id_variant, "equipping an armour slot"
        );
        Ok(McpePacket::from(ItemStackRequestPacket {
            requests: vec![ItemStackRequestPacketDataRequestData {
                client_request_id: TypedClientNetIdstructItemStackRequestIdTagint32T0 {
                    id: request_id,
                },
                actions: vec![
                    ItemStackRequestPacketDataRequestDataActionsItem::PlaceActionData(
                        ItemStackRequestCerealPlaceActionData {
                            actiontype: EnumsItemStackRequestActionType::Place,
                            amount: 1,
                            source: ItemStackRequestCerealSlotInfoData {
                                fullcontainername: FullContainerName {
                                    container_name: EnumsContainerEnumName::HotbarContainer,
                                    dynamic_id: None,
                                },
                                slot,
                                net_id_variant,
                            },
                            destination: ItemStackRequestCerealSlotInfoData {
                                fullcontainername: FullContainerName {
                                    container_name: EnumsContainerEnumName::ArmorContainer,
                                    dynamic_id: None,
                                },
                                slot: armour,
                                net_id_variant: 0,
                            },
                        },
                    ),
                ],
                ..Default::default()
            }],
        }))
    }

    fn old_swap(&self, [a, b]: [usize; 2], honest: bool) -> InventoryTransactionPacket {
        let [in_a, in_b] = [a, b].map(|slot| self.inventory[slot].clone().unwrap_or_default());
        let change = |slot: usize, from: &_, to: &_| InventoryAction {
            source: InventorySource {
                source_type: EnumsInventorySourceType::ContainerInventory,
                container_id: Some(0),
                ..Default::default()
            },
            slot: slot as u32,
            from_item: Clone::clone(from),
            to_item: Clone::clone(to),
        };
        let mut actions = vec![change(b, &in_b, &in_a)];
        if honest {
            actions.push(change(a, &in_a, &in_b));
        }
        InventoryTransactionPacket {
            transaction: InventoryTransactionPacketTransaction::NormalTransactionData(
                NormalTransactionData {
                    actions: InventoryTransaction { actions },
                },
            ),
            ..Default::default()
        }
    }

    /// The client opens its own inventory.
    fn open_inventory(&self) -> McpePacket {
        McpePacket::from(InteractPacket {
            action: EnumsInteractPacketPayloadAction::OpenInventory,
            target_runtime_id: ActorRuntimeId {
                actor_runtime_id: self.runtime_id,
            },
            position: None,
        })
    }

    /// The next request id (negative and odd, as a client's).
    fn request_id(&mut self) -> Result<i32> {
        let id = self.next_request_id;
        self.next_request_id = id.checked_sub(2).context("stack request ID exhausted")?;
        Ok(id)
    }

    /// `ItemStackRequest`: an item and lapis from the hotbar into the table.
    fn enchant_put_request(&mut self, put: EnchantPut) -> Result<McpePacket> {
        ensure!(
            self.inventory_window.is_some(),
            "no enchanting table is open"
        );
        self.enchant_slots.clear();
        self.offers.clear();
        let mut actions = Vec::new();
        for (from, amount, container, slot) in [
            (
                put.lapis,
                put.count,
                EnumsContainerEnumName::EnchantingMaterialContainer,
                ENCHANT_MATERIAL,
            ),
            (
                put.item,
                1,
                EnumsContainerEnumName::EnchantingInputContainer,
                ENCHANT_INPUT,
            ),
        ] {
            if amount == 0 {
                continue;
            }
            let net_id = self.inventory[usize::from(from)]
                .as_ref()
                .and_then(|stack| stack.net_id_variant)
                .with_context(|| format!("hotbar slot {from} has no synchronized stack"))?;
            actions.push(
                ItemStackRequestPacketDataRequestDataActionsItem::PlaceActionData(
                    ItemStackRequestCerealPlaceActionData {
                        actiontype: EnumsItemStackRequestActionType::Place,
                        amount,
                        source: slot_info(EnumsContainerEnumName::HotbarContainer, from, net_id),
                        destination: slot_info(container, slot, 0),
                    },
                ),
            );
        }
        let id = self.request_id()?;
        info!(?put, id, "filling the enchanting table");
        Ok(stack_request(id, actions))
    }

    /// `ItemStackRequest`: what the table still holds back to the hotbar;
    /// nothing when it is empty.
    fn enchant_take_request(&mut self, to: [u8; 2]) -> Result<Option<McpePacket>> {
        let mut actions = Vec::new();
        for (container, slot, to) in [
            (
                EnumsContainerEnumName::EnchantingInputContainer,
                ENCHANT_INPUT,
                to[0],
            ),
            (
                EnumsContainerEnumName::EnchantingMaterialContainer,
                ENCHANT_MATERIAL,
                to[1],
            ),
        ] {
            let Some((net_id, amount)) = self.enchant_slots.remove(&slot) else {
                continue;
            };
            if amount == 0 {
                continue;
            }
            actions.push(
                ItemStackRequestPacketDataRequestDataActionsItem::PlaceActionData(
                    ItemStackRequestCerealPlaceActionData {
                        actiontype: EnumsItemStackRequestActionType::Place,
                        amount,
                        source: slot_info(container, slot, net_id),
                        destination: slot_info(EnumsContainerEnumName::HotbarContainer, to, 0),
                    },
                ),
            );
        }
        if actions.is_empty() {
            return Ok(None);
        }
        let id = self.request_id()?;
        info!(?to, id, "emptying the enchanting table");
        Ok(Some(stack_request(id, actions)))
    }

    /// `ItemStackRequest`: the craft an enchant is, its actions in the order of
    /// the captured client's (craft, item, lapis, result).
    fn enchant_request(&mut self, order: EnchantOrder) -> Result<McpePacket> {
        use ItemStackRequestPacketDataRequestDataActionsItem as Action;
        /// Where a craft's result lies.
        const OUTPUT: u8 = 50;
        let offer = |position: u8| {
            self.offers
                .get(usize::from(position))
                .copied()
                .with_context(|| format!("no offer {position} was shown"))
        };
        let (mut position, mut lapis) = (order.position, order.lapis);
        let (mut cost, mut net_id) = offer(position)?;
        if let Some((max, other)) = order.unless
            && cost > max
        {
            (position, lapis) = (other, other + 1);
            (cost, net_id) = offer(position)?;
        }
        let mut consumed = vec![(
            EnumsContainerEnumName::EnchantingInputContainer,
            ENCHANT_INPUT,
            1,
        )];
        if lapis > 0 {
            consumed.push((
                EnumsContainerEnumName::EnchantingMaterialContainer,
                ENCHANT_MATERIAL,
                lapis,
            ));
        }
        let id = self.request_id()?;
        let mut actions = vec![Action::CraftRecipeActionData(
            ItemStackRequestCerealCraftRecipeActionData {
                actiontype: EnumsItemStackRequestActionType::CraftRecipe,
                recipe_net_id: TypedServerNetIdstructRecipeNetIdTag { raw_id: net_id },
                numberofrequestedcrafts: 1,
            },
        )];
        for (container, slot, amount) in consumed {
            let (stack, _) = self
                .enchant_slots
                .get(&slot)
                .with_context(|| format!("the table's slot {slot} was not answered"))?;
            actions.push(Action::ConsumeActionData(
                ItemStackRequestCerealConsumeActionData {
                    actiontype: EnumsItemStackRequestActionType::Consume,
                    amount,
                    source: slot_info(container, slot, *stack),
                },
            ));
        }
        actions.push(Action::PlaceActionData(
            ItemStackRequestCerealPlaceActionData {
                actiontype: EnumsItemStackRequestActionType::Place,
                amount: 1,
                source: slot_info(EnumsContainerEnumName::CreatedOutputContainer, OUTPUT, id),
                destination: slot_info(EnumsContainerEnumName::HotbarContainer, order.to, 0),
            },
        ));
        info!(position, cost, lapis, id, "asking for an enchantment");
        Ok(stack_request(id, actions))
    }

    /// `ItemStackRequest`: one request that lays the grid, one that crafts
    /// `craft`'s recipe from it, one that takes back what a refused craft
    /// leaves in the grid (BDS keeps it there; refused itself when the craft
    /// went through). The later ones name what the first moved by its request
    /// id, as a client that has no answer yet does.
    fn craft_request(&mut self, craft: &CraftOrder) -> Result<McpePacket> {
        use ItemStackRequestPacketDataRequestDataActionsItem as Action;
        /// The first cell of the inventory's grid, and the result's slot.
        const GRID: u8 = 28;
        const OUTPUT: u8 = 50;
        let place = |amount, source, destination| {
            Action::PlaceActionData(ItemStackRequestCerealPlaceActionData {
                actiontype: EnumsItemStackRequestActionType::Place,
                amount,
                source,
                destination,
            })
        };
        let (lay, make, undo) = (self.request_id()?, self.request_id()?, self.request_id()?);
        let mut free =
            (0..9).filter(|slot| *slot != craft.to && !craft.grid.contains(&Some(*slot)));
        let (mut laid, mut undone) = (Vec::new(), Vec::new());
        let mut made = vec![Action::CraftRecipeActionData(
            ItemStackRequestCerealCraftRecipeActionData {
                actiontype: EnumsItemStackRequestActionType::CraftRecipe,
                recipe_net_id: TypedServerNetIdstructRecipeNetIdTag {
                    raw_id: craft.recipe,
                },
                numberofrequestedcrafts: 1,
            },
        )];
        for (cell, from) in (GRID..).zip(&craft.grid) {
            let Some(from) = *from else { continue };
            let net_id = self.inventory[usize::from(from)]
                .as_ref()
                .and_then(|stack| stack.net_id_variant)
                .with_context(|| format!("hotbar slot {from} has no synchronized stack"))?;
            laid.push(place(
                1,
                slot_info(EnumsContainerEnumName::HotbarContainer, from, net_id),
                slot_info(EnumsContainerEnumName::CraftingInputContainer, cell, 0),
            ));
            made.push(Action::ConsumeActionData(
                ItemStackRequestCerealConsumeActionData {
                    actiontype: EnumsItemStackRequestActionType::Consume,
                    amount: 1,
                    source: slot_info(EnumsContainerEnumName::CraftingInputContainer, cell, lay),
                },
            ));
            let back = free.next().context("no free hotbar slot")?;
            undone.push(place(
                1,
                slot_info(EnumsContainerEnumName::CraftingInputContainer, cell, lay),
                slot_info(EnumsContainerEnumName::HotbarContainer, back, 0),
            ));
        }
        made.push(place(
            craft.count,
            slot_info(EnumsContainerEnumName::CreatedOutputContainer, OUTPUT, make),
            slot_info(EnumsContainerEnumName::HotbarContainer, craft.to, 0),
        ));
        info!(?craft, lay, make, "crafting in the inventory");
        let request = |id, actions| ItemStackRequestPacketDataRequestData {
            client_request_id: TypedClientNetIdstructItemStackRequestIdTagint32T0 { id },
            actions,
            ..Default::default()
        };
        Ok(McpePacket::from(ItemStackRequestPacket {
            requests: vec![
                request(lay, laid),
                request(make, made),
                request(undo, undone),
            ],
        }))
    }

    /// This tick's controls: the held keys, and the jump key while a `jump`
    /// order lasts.
    fn tick_controls(&mut self) -> Controls {
        let mut controls = self.controls;
        controls.jump = self.jump_ticks > 0;
        self.jump_ticks = self.jump_ticks.saturating_sub(1);
        controls
    }

    /// A `Late` teleport whose inputs ran out: put the body there at rest and
    /// acknowledge it with this input.
    fn follow_late_teleport(&mut self) {
        let Some(pending) = &mut self.pending_teleport else {
            return;
        };
        if pending.inputs > 0 {
            pending.inputs -= 1;
            return;
        }
        let pending = self.pending_teleport.take().expect("checked above");
        self.body.feet = self.body.feet_from_network(pending.position);
        self.body.velocity = [0.0; 3];
        self.body.on_ground = pending.on_ground;
        self.history.clear();
        self.rest = true;
        self.controls.pitch = pending.pitch;
        self.controls.yaw = pending.yaw;
        self.teleported = true;
        info!(tick = self.tick, position = ?pending.position, "followed a late teleport");
    }

    /// The next input of a `walk` order: the order as it was, and the step
    /// it moves the feet by. Turns the controls by its yaw and pitch steps.
    fn walk_input(&mut self) -> Option<(Walk, [f32; 3])> {
        let walk = self.walk.as_mut()?;
        let thousandths = |value: i64| value as f32 / 1000.0;
        let step = walk.step.map(thousandths);
        self.controls.yaw += thousandths(walk.turn);
        self.controls.pitch += thousandths(walk.tilt);
        let current = *walk;
        walk.remaining = walk.remaining.saturating_sub(1);
        if walk.remaining == 0 {
            self.walk = None;
        }
        Some((current, step))
    }

    /// One tick: move the body, then the `PlayerAuthInput` that reports it
    /// and the sub-chunk requests the new position makes due.
    fn auth_input(&mut self) -> Result<Vec<McpePacket>> {
        use EnumsPlayerAuthInputPacketPayloadInputData as Flag;
        self.tick += 1;
        for (offset, drift) in self.offset.iter_mut().zip(self.drift) {
            *offset += drift;
        }
        let script = match &mut self.scenarios {
            Some(script) => Some(script.tick(self.tick, self.runtime_id)?),
            None => None,
        };
        if let Some((yaw, pitch)) = script.as_ref().and_then(|tick| tick.look) {
            self.controls.yaw = yaw;
            self.controls.pitch = pitch;
        }
        if let Some(script) = &script {
            match script.input {
                Some(input) => {
                    self.controls = input.controls;
                    self.jump_ticks = u32::from(input.controls.jump);
                    self.glide |= input.glide;
                    self.pressed.extend(script.press.iter().copied());
                    if let Some(script) = &self.scenarios {
                        self.offset = script.offset;
                    }
                }
                None => {
                    let pitch = self.controls.pitch;
                    self.controls = Controls {
                        forward: if script.nudge { 1.0 } else { 0.0 },
                        yaw: self.controls.yaw,
                        pitch: if pitch.is_finite() { pitch } else { 0.0 },
                        ..Default::default()
                    };
                    self.offset = [0.0; 3];
                }
            }
        }
        self.follow_late_teleport();
        let walk = self.walk_input();
        let mut controls = self.tick_controls();
        // Only the input's own rotation carries a pitch that is no number:
        // the client's copy would lose its place to it.
        let sent_pitch = controls.pitch;
        if !sent_pitch.is_finite() {
            controls.pitch = 0.0;
        }
        let controls = controls;
        let previous = std::mem::replace(&mut self.previous_controls, controls);
        let flags = script.as_ref().and_then(|tick| tick.flags);
        let key_derived = flags.is_some_and(FlagSource::from_keys);
        let glide_key = self.glide;
        // The jump key opens it, if the client means to.
        self.body.elytra = std::mem::take(&mut self.glide);
        let was_in_water = self.body.in_water;
        let changes = if let Some((_, step)) = walk {
            for (feet, step) in self.body.feet.iter_mut().zip(step) {
                *feet += step;
            }
            self.body.velocity = [0.0; 3];
            self.rest = false;
            physics::Changes::default()
        } else if std::mem::take(&mut self.rest) || self.riding.seated() {
            physics::Changes::default()
        } else {
            physics::step(&mut self.body, &controls, &self.world)
        };
        if self.body.in_water != was_in_water {
            info!(tick = self.tick, in_water = self.body.in_water, feet = ?self.body.feet, "water");
        }
        self.history.push_back(Frame {
            tick: self.tick,
            controls,
            step: walk.map(|(_, step)| step),
            after: self.body,
        });
        while self.history.len() > HISTORY {
            self.history.pop_front();
        }
        let actions = self.block_actions();
        let mut input_data = self.held.clone();
        let teleported = std::mem::take(&mut self.teleported);
        let derived = match walk {
            // A walk reports its own keys and ground contact.
            Some((walk, _)) => [
                (walk.forward, Flag::Up),
                (walk.grounded, Flag::VerticalCollision),
                (teleported, Flag::HandledTeleport),
            ]
            .into_iter()
            .filter_map(|(on, flag)| on.then_some(flag))
            .collect(),
            None if key_derived => key_flags(&controls, &previous, glide_key, teleported),
            None => movement_flags(
                &controls,
                &self.body,
                &changes,
                self.jump_was_held,
                teleported,
            ),
        };
        for flag in self.pressed.drain(..).chain(derived) {
            if flags == Some(FlagSource::Held)
                && matches!(
                    flag,
                    Flag::Sprinting | Flag::StartSprinting | Flag::StopSprinting
                )
            {
                continue;
            }
            if !input_data.contains(&flag) {
                input_data.push(flag);
            }
        }
        self.jump_was_held = controls.jump;
        let player_block_actions = if actions.is_empty() {
            None
        } else {
            input_data.push(EnumsPlayerAuthInputPacketPayloadInputData::PerformBlockActions);
            Some(actions)
        };
        let item_use_transaction = self.packed_use.take().map(|item_use_transaction| {
            input_data.push(EnumsPlayerAuthInputPacketPayloadInputData::PerformItemInteraction);
            PackedItemUseLegacyInventoryTransaction {
                legacy_request_id: Default::default(),
                legacy_set_item_slots: None,
                item_use_transaction,
            }
        });
        let rotation = Vec2 {
            x: sent_pitch,
            y: controls.yaw,
        };
        // The keys as pressed: BDS applies the sneak's 0.3 itself (a vector
        // already scaled is slowed again on its diagonals). A walk presses
        // forward or nothing.
        let move_vector = match walk {
            Some((walk, _)) => Vec2 {
                x: 0.0,
                y: if walk.forward { 1.0 } else { 0.0 },
            },
            None => Vec2 {
                x: controls.strafe,
                y: controls.forward,
            },
        };
        // A scenario may send other analog and raw vectors.
        let sent = |vector: fn(&scenario::TickInput) -> [f32; 2]| {
            script
                .as_ref()
                .and_then(|tick| tick.input.as_ref())
                .map(vector)
                .map_or_else(|| move_vector.clone(), |[x, y]| Vec2 { x, y })
        };
        let (analog_move_vector, raw_move_vector) = (sent(|i| i.analog), sent(|i| i.raw));
        // A steering client's inputs name its vehicle, and their position is the vehicle's.
        let claim = self.riding.next(controls.forward > 0.0);
        let mut position = self.position();
        let [mut vx, mut vy, mut vz] = self.body.velocity;
        if let Some(claim) = &claim {
            input_data.push(Flag::IsInClientPredictedVehicle);
            let [x, y, z] = claim.position;
            position = Vec3 { x, y, z };
            [vx, vy, vz] = claim.moved;
        }
        if let Some(claimed) = self.claimed_speed {
            [vx, vy, vz] = claimed;
        }
        let (yaw, pitch) = (controls.yaw.to_radians(), controls.pitch.to_radians());
        let mut packets = vec![McpePacket::from(PlayerAuthInputPacket {
            player_rotation: rotation.clone(),
            player_head_rotation: controls.yaw,
            interact_rotation: rotation,
            position,
            vehicle_rotation: claim.map(|claim| Vec2 {
                x: 0.0,
                y: claim.yaw,
            }),
            client_predicted_vehicle: claim.map(|claim| ActorUniqueId {
                actor_unique_id: claim.vehicle,
            }),
            move_vector,
            analog_move_vector,
            raw_move_vector,
            pos_delta: Vec3 {
                x: vx,
                y: vy,
                z: vz,
            },
            camera_orientation: Vec3 {
                x: -math::sin(yaw) * math::cos(pitch),
                y: -math::sin(pitch),
                z: math::cos(yaw) * math::cos(pitch),
            },
            input_data,
            input_mode: EnumsInputMode::Mouse,
            play_mode: EnumsClientPlayMode::Normal,
            new_interaction_model: EnumsNewInteractionModel::Crosshair,
            client_tick: PlayerInputTick {
                inputtick: self.tick,
            },
            player_block_actions,
            item_use_transaction,
            ..Default::default()
        })];
        packets.extend(
            self.world
                .request_near(self.body.feet)
                .into_iter()
                .map(McpePacket::from),
        );
        let around = physics::Aabb::from_feet(self.body.feet, 0.6, 1.8).expand([0.0, -1.0, 0.0]);
        let loaded = self.world.loaded(&around);
        let ack = self.action(EnumsPlayerActionType::ChangeDimensionAck);
        packets.extend(self.travel.input(loaded, || ack));
        for command in script.into_iter().flat_map(|s| s.commands) {
            packets.push(self.command(command));
        }
        if self.scenarios.as_ref().is_some_and(ScenarioScript::done) {
            self.quit = true;
        }
        Ok(packets)
    }

    /// Set the body's state after input `tick` to what the server says and
    /// replay the inputs sent since, as the client's rewind does. Returns
    /// the state the client had predicted for that tick.
    fn rewind(&mut self, tick: u64, apply: impl FnOnce(&mut Body)) -> Result<Body> {
        let index = self.history.iter().position(|frame| frame.tick == tick);
        let Some(index) = index else {
            // Older than the history, or not sent yet: it is the state now.
            let predicted = self.body;
            apply(&mut self.body);
            self.history.clear();
            return Ok(predicted);
        };
        let predicted = self.history[index].after;
        let mut body = predicted;
        apply(&mut body);
        self.history[index].after = body;
        for frame in self.history.iter_mut().skip(index + 1) {
            match frame.step {
                Some(step) => {
                    for (feet, step) in body.feet.iter_mut().zip(step) {
                        *feet += step;
                    }
                }
                None => {
                    physics::step(&mut body, &frame.controls, &self.world);
                }
            }
            frame.after = body;
        }
        self.body = body;
        Ok(predicted)
    }

    /// A teleport after input `tick`: BDS does not move the player for the
    /// next input (it answers an input already on its way with a correction
    /// to the teleport, and simulates nothing for one that handles it), so
    /// the body rests at the destination through input `tick + 1` and the
    /// inputs after it run from there.
    fn teleport(&mut self, tick: u64, position: [f32; 3], on_ground: bool) -> Result<()> {
        let place = |body: &mut Body| {
            body.feet = body.feet_from_network(position);
            body.velocity = [0.0; 3];
            body.on_ground = on_ground;
        };
        if self.history.iter().any(|frame| frame.tick == tick + 1) {
            self.rewind(tick + 1, place)?;
        } else {
            place(&mut self.body);
            self.history.clear();
            self.rest = true;
        }
        Ok(())
    }

    /// `CorrectPlayerMovePrediction`: BDS's state after that input.
    fn correct(
        &mut self,
        packet: &jolyne::valentine::CorrectPlayerMovePredictionPacket,
    ) -> Result<()> {
        use jolyne::valentine::EnumsRewindType;
        if packet.prediction_type != EnumsRewindType::Player {
            info!(?packet, "BDS corrected the vehicle");
            let pos = &packet.pos;
            self.riding.corrected([pos.x, pos.y, pos.z]);
            return Ok(());
        }
        let tick = packet.tick.inputtick;
        let position = [packet.pos.x, packet.pos.y, packet.pos.z];
        let velocity = [packet.pos_delta.x, packet.pos_delta.y, packet.pos_delta.z];
        if !self.follow_corrections {
            self.corrections += 1;
            warn!(
                tick,
                ?position,
                ?velocity,
                on_ground = packet.on_ground,
                "BDS correction ignored"
            );
            return Ok(());
        }
        let predicted = self.rewind(tick, |body| {
            body.feet = body.feet_from_network(position);
            body.velocity = velocity;
            body.on_ground = packet.on_ground;
        })?;
        let feet = predicted.feet_from_network(position);
        let agreed = (0..3).all(|axis| {
            (feet[axis] - predicted.feet[axis]).abs() < 1.0e-4
                && (velocity[axis] - predicted.velocity[axis]).abs() < 1.0e-4
        });
        if agreed {
            // The answer to an input sent before a teleport arrived.
            info!(tick, "BDS confirmed the predicted state");
            return Ok(());
        }
        self.corrections += 1;
        warn!(
            tick,
            predicted_feet = ?predicted.feet,
            corrected_feet = ?feet,
            predicted_velocity = ?predicted.velocity,
            corrected_velocity = ?velocity,
            on_ground = packet.on_ground,
            "BDS corrected the movement"
        );
        Ok(())
    }

    fn action(&self, action: EnumsPlayerActionType) -> McpePacket {
        McpePacket::from(PlayerActionPacket {
            player_runtime_id: ActorRuntimeId {
                actor_runtime_id: self.runtime_id,
            },
            action,
            face: -1,
            ..Default::default()
        })
    }

    /// Follows server-set positions and returns the acknowledgements a
    /// vanilla client sends.
    fn handle(&mut self, packet: McpePacketData) -> Result<Vec<McpePacket>> {
        match packet {
            McpePacketData::MovePlayerPacket(packet)
                if packet.player_runtime_id.actor_runtime_id == self.runtime_id =>
            {
                let position = [packet.position.x, packet.position.y, packet.position.z];
                info!(
                    tick = packet.tick.inputtick,
                    ?position,
                    mode = ?packet.position_mode,
                    probe = ?self.teleport_mode,
                    "server teleport"
                );
                if let Some(script) = &mut self.scenarios {
                    script.teleported(packet.tick.inputtick);
                }
                match self.teleport_mode {
                    TeleportMode::Follow => {
                        self.teleport(packet.tick.inputtick, position, packet.on_ground)?;
                        self.controls.pitch = packet.rotation.x;
                        self.controls.yaw = packet.rotation.y;
                        self.teleported = true;
                    }
                    TeleportMode::Late(inputs) => {
                        self.pending_teleport = Some(PendingTeleport {
                            inputs,
                            position,
                            on_ground: packet.on_ground,
                            pitch: packet.rotation.x,
                            yaw: packet.rotation.y,
                        });
                    }
                    TeleportMode::Ignore => {}
                    TeleportMode::Fake => self.teleported = true,
                }
            }
            McpePacketData::SetActorMotionPacket(packet)
                if packet.target_runtime_id.actor_runtime_id == self.runtime_id =>
            {
                self.body.velocity = [packet.motion.x, packet.motion.y, packet.motion.z];
            }
            McpePacketData::UpdateAttributesPacket(packet)
                if packet.target_runtime_id.actor_runtime_id == self.runtime_id =>
            {
                if let Some(movement) = packet
                    .attribute_list
                    .iter()
                    .find(|attribute| attribute.name == "minecraft:movement")
                {
                    info!(
                        speed = movement.current_value,
                        tick = packet.tick.inputtick,
                        "movement speed"
                    );
                    self.body.movement_speed = movement.current_value;
                }
            }
            McpePacketData::SetActorDataPacket(packet)
                if packet.target_runtime_id.actor_runtime_id == self.runtime_id =>
            {
                for row in &packet.actor_data.data {
                    if let (0, DataItemEntryPayload::DataItemInt64Payload(flags)) =
                        (row.id, &row.payload)
                    {
                        let bit = |flag: u32| flags.value as u64 & (1u64 << flag) != 0;
                        info!(
                            tick = packet.tick.inputtick,
                            sneaking = bit(actor_flags::SNEAKING),
                            sprinting = bit(actor_flags::SPRINTING),
                            swimming = bit(actor_flags::SWIMMING),
                            gliding = bit(actor_flags::GLIDING),
                            "server flags"
                        );
                    }
                }
            }
            McpePacketData::MobEffectPacket(packet)
                if packet.target_runtime_id.actor_runtime_id == self.runtime_id =>
            {
                let on = packet.event_id != EnumsMobEffectPacketPayloadEvent::Remove;
                // Effect ids 8 (jump boost) and 27 (slow falling).
                match packet.effect_id {
                    8 => {
                        self.body.jump_boost = if on {
                            u8::try_from(packet.effect_amplifier + 1)?
                        } else {
                            0
                        }
                    }
                    27 => self.body.slow_falling = on,
                    _ => {}
                }
            }
            McpePacketData::LevelChunkPacket(packet) => {
                return Ok(self
                    .world
                    .level_chunk(&packet, self.body.feet)?
                    .into_iter()
                    .map(McpePacket::from)
                    .collect());
            }
            McpePacketData::SubChunkPacket(packet) => self.world.sub_chunk(&packet)?,
            McpePacketData::SetActorLinkPacket(packet) => {
                let changed = self.riding.link(&packet.link);
                if changed {
                    info!(link = ?packet.link, tick = self.tick, "the seat changed");
                }
            }
            McpePacketData::MoveActorDeltaPacket(packet) => {
                let data = packet.move_data;
                self.riding.moved(
                    data.actor_runtime_id.actor_runtime_id,
                    [
                        data.new_position_x,
                        data.new_position_y,
                        data.new_position_z,
                    ],
                );
            }
            McpePacketData::MoveActorAbsolutePacket(packet) => {
                let data = packet.move_data;
                let Vec3 { x, y, z } = data.position;
                self.riding
                    .moved(data.actor_runtime_id.actor_runtime_id, [x, y, z].map(Some));
            }
            McpePacketData::AddActorPacket(actor) => {
                let Vec3 { x, y, z } = actor.position;
                self.riding.added(
                    actor.target_actor_id.actor_unique_id,
                    actor.target_runtime_id.actor_runtime_id,
                    [x, y, z],
                );
                let name = actor.actor_data.data.iter().find_map(|entry| {
                    match (&entry.id, &entry.payload) {
                        (4, DataItemEntryPayload::DataItemStringPayload(name)) => {
                            Some(name.value.to_string())
                        }
                        _ => None,
                    }
                });
                for name in [
                    name.filter(|name| !name.is_empty()),
                    Some(actor.actor_type.to_string()),
                    Some(actor.target_actor_id.actor_unique_id.to_string()),
                ]
                .into_iter()
                .flatten()
                {
                    self.named
                        .insert(name, actor.target_runtime_id.actor_runtime_id);
                }
            }
            McpePacketData::UpdateBlockPacket(packet) => {
                let pos = &packet.block_position;
                self.world.set_block(
                    [pos.x, pos.y, pos.z],
                    packet.block_runtime_id,
                    packet.layer as usize,
                )?;
            }
            McpePacketData::UpdateSubChunkBlocksPacket(packet) => {
                for (layer, entries) in [
                    packet.blocks_changed.blocks_changed_standards,
                    packet.blocks_changed.blocks_changed_extras,
                ]
                .into_iter()
                .enumerate()
                {
                    for entry in entries {
                        let pos = &entry.pos;
                        self.world
                            .set_block([pos.x, pos.y, pos.z], entry.runtime_id, layer)?;
                    }
                }
            }
            McpePacketData::TextPacket(text) => {
                if let Some(order) = parse_order(&format!("{:?}", text.body)) {
                    info!("order {order:?}");
                    return self.order(order);
                }
            }
            McpePacketData::InventoryContentPacket(content) => {
                self.stacks.content(&content);
                if content.container_id == 0 {
                    self.inventory = std::array::from_fn(|_| None);
                    for (slot, item) in content.slots.into_iter().take(36).enumerate() {
                        self.inventory[slot] = Some(item);
                    }
                }
            }
            McpePacketData::InventorySlotPacket(slot) => {
                self.stacks.slot(&slot);
                if slot.container_id == 0 && slot.slot < 36 {
                    self.inventory[slot.slot as usize] = Some(slot.item);
                }
            }
            // How BDS tells of a stack a command or a script put in a slot.
            McpePacketData::InventoryTransactionPacket(packet) => {
                let InventoryTransactionPacketTransaction::NormalTransactionData(moved) =
                    packet.transaction
                else {
                    return Ok(Vec::new());
                };
                for action in moved.actions.actions {
                    if action.source.source_type == EnumsInventorySourceType::ContainerInventory
                        && action.source.container_id == Some(0)
                        && action.slot < 36
                    {
                        self.stacks.slot(&InventorySlotPacket {
                            container_id: 0,
                            slot: action.slot,
                            item: action.to_item.clone(),
                            ..Default::default()
                        });
                        self.inventory[action.slot as usize] = Some(action.to_item);
                    }
                }
            }
            McpePacketData::PlayerEnchantOptionsPacket(offered) => {
                self.offers = offered
                    .options
                    .iter()
                    .map(|offer| (offer.cost, offer.enchant_net_id.raw_id))
                    .collect();
                self.stacks
                    .enchanting(self.offers.iter().map(|(_, recipe)| *recipe));
                info!(offers = ?self.offers, "enchanting offers");
            }
            // A trade screen has no ContainerOpen.
            McpePacketData::UpdateTradePacket(trade) => {
                self.inventory_window = Some((trade.container_id, trade.type_));
                self.stacks.trade(&trade.data.0)?;
            }
            // Nor has the one of a mount.
            McpePacketData::UpdateEquipPacket(equip) => {
                self.inventory_window = Some((equip.container_id, equip.type_));
            }
            McpePacketData::ItemStackResponsePacket(answer) => {
                self.stacks.answer(&answer);
                for response in &answer.responses {
                    info!(result = ?response.result, id = response.client_request_id.id, "item stack response");
                    for container in response.containers.iter().flatten() {
                        if !matches!(
                            container.full_container_name.container_name,
                            EnumsContainerEnumName::EnchantingInputContainer
                                | EnumsContainerEnumName::EnchantingMaterialContainer
                        ) {
                            continue;
                        }
                        for slot in &container.slots {
                            let id = slot.item_stack_net_id.as_ref().map_or(0, |id| id.id);
                            self.enchant_slots.insert(slot.slot, (id, slot.amount));
                        }
                    }
                }
            }
            McpePacketData::ContainerOpenPacket(open) => {
                self.inventory_window = Some((open.container_id, open.container_type));
                if let Some(drop) = self.pending_drop.take() {
                    return Ok(vec![self.drop_request(drop)?]);
                }
                if let Some((slot, armour)) = self.pending_equip.take() {
                    return Ok(vec![self.equip_request(slot, armour)?]);
                }
                if let Some(craft) = self.pending_craft.take() {
                    let request = self.craft_request(&craft)?;
                    return Ok([request]
                        .into_iter()
                        .chain(self.close_inventory())
                        .collect());
                }
            }
            McpePacketData::ContainerClosePacket(close)
                if self
                    .inventory_window
                    .is_some_and(|(id, _)| id == close.container_id) =>
            {
                self.inventory_window = None;
                if close.server_initiated_close {
                    return Ok(vec![McpePacket::from(ContainerClosePacket {
                        server_initiated_close: false,
                        ..close
                    })]);
                }
            }
            McpePacketData::CorrectPlayerMovePredictionPacket(packet) => self.correct(&packet)?,
            McpePacketData::BlockActorDataPacket(data) => {
                let pos = data.block_position;
                self.actors
                    .insert([pos.x, pos.y, pos.z], data.actor_data_tags.0.to_vec());
            }
            McpePacketData::ChangeDimensionPacket(packet) => {
                info!(
                    dimension = packet.dimension_id.value,
                    position = ?packet.position,
                    respawn = packet.respawn,
                    screen = ?packet.loading_screen_id,
                    "dimension change"
                );
                self.world.enter(packet.dimension_id.value)?;
                if !self.travel.stay {
                    self.place(&packet.position, false);
                }
                let ack = self.action(EnumsPlayerActionType::ChangeDimensionAck);
                return Ok(self.travel.begin(packet.loading_screen_id, ack));
            }
            McpePacketData::RespawnPacket(packet) => match packet.state {
                EnumsPlayerRespawnState::SearchingForSpawn => {
                    return Ok(vec![
                        McpePacket::from(RespawnPacket {
                            position: packet.position,
                            state: EnumsPlayerRespawnState::ClientReadyToSpawn,
                            player_runtime_id: ActorRuntimeId {
                                actor_runtime_id: self.runtime_id,
                            },
                        }),
                        self.action(EnumsPlayerActionType::Respawn),
                    ]);
                }
                EnumsPlayerRespawnState::ReadyToSpawn => {
                    info!(position = ?packet.position, probe = ?self.teleport_mode, "respawn position");
                    if matches!(
                        self.teleport_mode,
                        TeleportMode::Follow | TeleportMode::Late(_)
                    ) {
                        self.place(&packet.position, false);
                    }
                }
                _ => {}
            },
            McpePacketData::NetworkStackLatencyPacket(mut latency) if latency.is_from_server => {
                latency.is_from_server = false;
                return Ok(vec![McpePacket::from(latency)]);
            }
            _ => {}
        }
        Ok(Vec::new())
    }
}

// Match bds-extractor's stack allowance for the large generated packet codecs
// on Windows debug builds, including the initial login/definition exchange.
const STACK_SIZE: usize = 64 * 1024 * 1024;

fn main() -> Result<()> {
    let args = Args::parse();
    std::thread::Builder::new()
        .name("bds-sweep-client".into())
        .stack_size(STACK_SIZE)
        .spawn(move || {
            tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .thread_stack_size(STACK_SIZE)
                .build()
                .context("building the sweep runtime")?
                .block_on(run(args))
        })
        .context("spawning the sweep client thread")?
        .join()
        .map_err(|_| anyhow::anyhow!("sweep client thread panicked"))?
}

async fn run(args: Args) -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info".parse().expect("static filter")),
        )
        .init();
    let script = match &args.script {
        Some(path) => parse_script(
            &std::fs::read_to_string(path)
                .with_context(|| format!("reading {}", path.display()))?,
        )?,
        None => Vec::new(),
    };
    if args.also.is_empty() {
        let capture = args.capture_dir.clone();
        return connect_and_play(&args, &args.name, args.uuid, capture, script, None).await;
    }
    ensure!(script.is_empty(), "--script and --also do not combine");
    // Lockstep: every client in this process, the first one taking the
    // plugin's tick lines.
    let names: Vec<String> = std::iter::once(args.name.clone())
        .chain(args.also.iter().cloned())
        .collect();
    let runtime_ids = Arc::new(Mutex::new(vec![None; names.len()]));
    let (scripts_tx, scripts_rx) = tokio::sync::mpsc::unbounded_channel();
    let mut controls = Vec::new();
    let mut to_sessions = Vec::new();
    for _ in &names {
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        to_sessions.push(tx);
        controls.push(Some(rx));
    }
    let coordinator = tokio::spawn(lockstep::coordinate(
        scripts_rx,
        to_sessions,
        runtime_ids.clone(),
        Duration::from_millis(args.lockstep_delay_ms),
    ));
    let args = Arc::new(args);
    let mut sessions = tokio::task::JoinSet::new();
    for (index, name) in names.iter().enumerate() {
        if index > 0 {
            // Wait for the previous client to spawn, then the login gap.
            while runtime_ids
                .lock()
                .map_err(|_| anyhow::anyhow!("runtime ids poisoned"))?[index - 1]
                .is_none()
            {
                if let Some(joined) = sessions.try_join_next() {
                    joined.context("session task")??;
                    bail!("client {} ended before it spawned", names[index - 1]);
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            tokio::time::sleep(Duration::from_secs(args.stagger)).await;
        }
        let link = SessionLink {
            index,
            runtime_ids: runtime_ids.clone(),
            controls: controls[index].take().expect("one receiver per client"),
            scripts: (index == 0).then(|| scripts_tx.clone()),
        };
        let capture = args.capture_dir.as_ref().map(|dir| {
            if index == 0 {
                dir.clone()
            } else {
                dir.join(name)
            }
        });
        let (args, name) = (args.clone(), name.clone());
        sessions.spawn(async move {
            connect_and_play(&args, &name, None, capture, Vec::new(), Some(link))
                .await
                .with_context(|| format!("client {name}"))
        });
    }
    drop(scripts_tx);
    // The run ends with the first client to end (the server stopping ends
    // them all), or the first failure, the coordinator's included: a
    // lockstep run must not fall back to the clients' own timers.
    let mut coordinator = coordinator;
    tokio::select! {
        joined = sessions.join_next() => {
            coordinator.abort();
            match joined {
                Some(joined) => joined.context("session task")?,
                None => Ok(()),
            }
        }
        ended = &mut coordinator => {
            match ended.context("lockstep coordinator task")? {
                Ok(()) => bail!("the lockstep coordinator stopped before the clients"),
                Err(error) => Err(error.context("lockstep coordinator")),
            }
        }
    }
}

/// Ties one lockstep session to the coordinator.
struct SessionLink {
    index: usize,
    runtime_ids: Arc<Mutex<Vec<Option<u64>>>>,
    controls: tokio::sync::mpsc::UnboundedReceiver<lockstep::Control>,
    /// The first client forwards the plugin's tick lines.
    scripts: Option<tokio::sync::mpsc::UnboundedSender<lockstep::Line>>,
}

async fn connect_and_play(
    args: &Args,
    name: &str,
    uuid: Option<uuid::Uuid>,
    capture_dir: Option<PathBuf>,
    script: Vec<(u64, Step)>,
    link: Option<SessionLink>,
) -> Result<()> {
    let mut config = ClientHandshakeConfig::random(args.addr, name);
    if let Some(uuid) = uuid {
        config.uuid = uuid;
    }
    let scenarios = args
        .scenarios
        .as_deref()
        .map(|path| {
            let offset = <[f32; 3]>::try_from(args.scenario_offset.as_slice())
                .context("--scenario-offset takes x,y,z")?;
            ScenarioScript::load(path, args.scenario_log.clone(), offset, args.flag_source)
        })
        .transpose()?;
    let recorder = capture_dir
        .as_ref()
        .map(|dir| {
            std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
            Recorder::create(&dir.join("packets.jsonl"), config.identity_key.clone())
                .map(|recorder| Arc::new(Mutex::new(recorder)))
        })
        .transpose()?;
    let play = Playing {
        config,
        timeout: Duration::from_secs(args.timeout),
        scenarios,
        script,
        link,
    };
    let session = async {
        match (args.transport, &recorder) {
            (TransportKind::Raknet, Some(recorder)) => {
                let local = args.from.map(|ip| SocketAddr::new(ip, 0));
                play.on(recording::connect_from(args.addr, local, recorder.clone()).await?)
                    .await
            }
            (TransportKind::Raknet, None) => {
                play.on(transport::raknet(args.addr, args.from).await?)
                    .await
            }
            (TransportKind::Nethernet, recorder) => {
                let key = &play.config.identity_key;
                let connected = transport::nethernet(args.addr, args.from, key).await?;
                match recorder {
                    Some(recorder) => {
                        play.on(RecordingTransport::new(connected, recorder.clone()))
                            .await
                    }
                    None => play.on(connected).await,
                }
            }
        }
    }
    .await;
    if let Some(recorder) = recorder {
        recorder
            .lock()
            .map_err(|_| anyhow::anyhow!("capture lock poisoned"))?
            .flush()?;
        info!(
            "capture complete: {}/packets.jsonl",
            capture_dir.as_ref().expect("capture directory").display()
        );
    }
    session
}

/// One player's session, before its connection.
struct Playing {
    config: ClientHandshakeConfig,
    /// Bounds the login.
    timeout: Duration,
    scenarios: Option<ScenarioScript>,
    script: Vec<(u64, Step)>,
    link: Option<SessionLink>,
}

impl Playing {
    /// Logs in over `transport` and plays.
    async fn on<T: Transport>(self, transport: T) -> Result<()> {
        let (name, uuid) = (self.config.display_name.clone(), self.config.uuid);
        let (play, game) = tokio::time::timeout(self.timeout, async {
            BedrockStream::<Handshake, Client, _>::from_transport(
                transport,
                ClientConfig::default(),
            )
            .await?
            .join(self.config)
            .await
        })
        .await
        .context("login timed out")?
        .context("login")?;
        info!("spawned as {name}");
        run_session(play, game, uuid, self.scenarios, self.script, self.link).await
    }
}

/// What one lockstep step makes `player` send.
fn lockstep_packets(
    player: &mut Player,
    acts: Vec<lockstep::SessionAct>,
) -> Result<Vec<McpePacket>> {
    let mut packets = Vec::new();
    for act in acts {
        match act {
            lockstep::SessionAct::Input => packets.extend(player.auth_input()?),
            lockstep::SessionAct::Attack(target) => packets.push(player.attack(target)),
            lockstep::SessionAct::Order(order) => packets.extend(player.order(order)?),
        }
    }
    Ok(packets)
}

async fn run_session<T: Transport>(
    mut play: BedrockStream<Play, Client, T>,
    game: GameData,
    uuid: uuid::Uuid,
    scenarios: Option<ScenarioScript>,
    script: Vec<(u64, Step)>,
    mut link: Option<SessionLink>,
) -> Result<()> {
    let mut player = Player::new(
        game.start_game.runtime_id.actor_runtime_id,
        game.start_game.position.clone(),
        game.start_game.rotation.clone(),
        uuid,
    );
    player.riding.own = game.start_game.entity_id.actor_unique_id;
    player.scenarios = scenarios;
    // A player saved in the Nether or the End joins there.
    player
        .world
        .enter(game.start_game.settings.spawn_settings.dimension)?;
    if let Some(link) = &link {
        link.runtime_ids
            .lock()
            .map_err(|_| anyhow::anyhow!("runtime ids poisoned"))?[link.index] =
            Some(player.runtime_id);
    }
    // A lockstep session sends inputs only when a tick line asks, from the
    // first one on.
    let mut lockstep = false;
    let mut ticker = tokio::time::interval(Duration::from_millis(50));
    let mut steps = script.into_iter().peekable();
    loop {
        tokio::select! {
            _ = ticker.tick(), if !lockstep => {
                if player.paused > 0 {
                    player.paused -= 1;
                    continue;
                }
                while let Some((_, step)) = steps.next_if(|(tick, _)| *tick <= player.tick + 1) {
                    match step {
                        Step::Exit => {
                            info!("script finished");
                            return Ok(());
                        }
                        Step::Command(command) => play.send_packet(command_request(&command)).await?,
                        Step::Order(order) => {
                            info!("script order {order:?}");
                            for packet in player.order(order)? {
                                play.send_packet(packet).await?;
                            }
                        }
                    }
                }
                for _ in 0..=std::mem::take(&mut player.burst) {
                    for packet in player.auth_input()? {
                        play.send_packet(packet).await?;
                    }
                }
            }
            control = async {
                match link.as_mut() {
                    Some(link) => link.controls.recv().await,
                    None => std::future::pending().await,
                }
            } => {
                let Some(control) = control else {
                    bail!("the lockstep coordinator is gone");
                };
                lockstep = true;
                let sent = async {
                    let packets = lockstep_packets(&mut player, control.acts)?;
                    if control.batch {
                        play.send_batch(&packets, true).await?;
                    } else {
                        for packet in packets {
                            play.send_packet(packet).await?;
                        }
                    }
                    Ok::<_, anyhow::Error>(())
                }
                .await;
                let failed = sent.as_ref().err().map(|error| anyhow::anyhow!("{error:#}"));
                let _ = control.done.send(sent);
                if let Some(error) = failed {
                    return Err(error);
                }
                if player.quit {
                    info!(corrections = player.corrections, "quitting");
                    play.close().await?;
                    return Ok(());
                }
            }
            packet = play.recv_packet_raw() => {
                let packet = match packet {
                    Ok(packet) => packet,
                    Err(JolyneError::Disconnected(disconnect)) => {
                        info!(
                            corrections = player.corrections,
                            "server closed the session: {:?}",
                            disconnect.packet.body()
                        );
                        return Ok(());
                    }
                    Err(error) => return Err(error.into()),
                };
                if packet.name().is_some_and(player_reads) {
                    let data = packet.decode()?.data;
                    if let (McpePacketData::TextPacket(text), Some(scripts)) =
                        (&data, link.as_ref().and_then(|link| link.scripts.as_ref()))
                        && let Some(script) = lockstep::parse_tick(&format!("{:?}", text.body))
                    {
                        if scripts
                            .send(lockstep::Line {
                                script: script?,
                                arrived: std::time::Instant::now(),
                            })
                            .is_err()
                        {
                            bail!("tick line after the lockstep coordinator stopped");
                        }
                        continue;
                    }
                    for reply in player.handle(data)? {
                        play.send_packet(reply).await?;
                    }
                    if player.quit {
                        info!(corrections = player.corrections, "quitting");
                        play.close().await?;
                        return Ok(());
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jolyne::valentine::{
        ContainerOpenPacket, InventoryAction, InventoryContentPacket, InventorySource,
        InventoryTransaction, McpePacketArgs, NormalTransactionData,
    };

    fn player() -> Player {
        Player::new(1, Vec3::default(), Vec2::default(), uuid::Uuid::nil())
    }

    #[test]
    fn walk_orders_step_position_and_yaw_each_input() {
        let order = parse_order(r#"{ message: "bds-sweep:walk 200 0 -100 10000 2 3" }"#).unwrap();
        let mut player = player();
        player.order(order).unwrap();
        for _ in 0..3 {
            player.auth_input().unwrap();
        }
        assert!((player.position().x - 0.4).abs() < 1e-6);
        assert!((player.position().z + 0.2).abs() < 1e-6);
        assert!((player.controls.yaw - 20.0).abs() < 1e-4);
        assert!(player.walk.is_none(), "the walk ends after its inputs");
        let tilted = parse_order("bds-sweep:walk 0 0 0 0 2 2 -1500").unwrap();
        player.order(tilted).unwrap();
        player.auth_input().unwrap();
        player.auth_input().unwrap();
        assert!((player.controls.pitch + 3.0).abs() < 1e-4);
    }

    #[test]
    fn probe_orders_parse() {
        assert_eq!(
            parse_order("bds-sweep:teleports late 3"),
            Some(Order::Teleports(TeleportMode::Late(3)))
        );
        assert_eq!(
            parse_order(r#"{ message: "bds-sweep:teleports ignore" }"#),
            Some(Order::Teleports(TeleportMode::Ignore))
        );
        assert_eq!(
            parse_order("bds-sweep:corrections ignore"),
            Some(Order::Corrections(false))
        );
        assert_eq!(
            parse_order("bds-sweep:offset 0 -450 300"),
            Some(Order::Offset([0, -450, 300]))
        );
        assert_eq!(
            parse_order("bds-sweep:claim-speed 0 0 4000 ;"),
            Some(Order::ClaimSpeed(Some([0, 0, 4000])))
        );
        assert_eq!(
            parse_order("bds-sweep:claim-speed off ;"),
            Some(Order::ClaimSpeed(None))
        );
        assert_eq!(parse_order("bds-sweep:teleports sometimes"), None);
    }

    #[test]
    fn a_late_teleport_is_followed_and_acknowledged_after_its_inputs() {
        use EnumsPlayerAuthInputPacketPayloadInputData as Flag;
        let mut player = player();
        player
            .order(Order::Teleports(TeleportMode::Late(2)))
            .unwrap();
        player
            .handle(McpePacketData::MovePlayerPacket(
                jolyne::valentine::MovePlayerPacket {
                    player_runtime_id: ActorRuntimeId {
                        actor_runtime_id: 1,
                    },
                    position: Vec3 {
                        x: 5.0,
                        y: 1.62001,
                        z: 0.0,
                    },
                    ..Default::default()
                },
            ))
            .unwrap();
        let flags = |packets: Vec<McpePacket>| match &packets[0].data {
            McpePacketData::PlayerAuthInputPacket(input) => (
                input.position.x,
                input.input_data.contains(&Flag::HandledTeleport),
            ),
            other => panic!("not an input: {other:?}"),
        };
        assert_eq!(flags(player.auth_input().unwrap()), (0.0, false));
        assert_eq!(flags(player.auth_input().unwrap()), (0.0, false));
        assert_eq!(flags(player.auth_input().unwrap()), (5.0, true));
        assert_eq!(flags(player.auth_input().unwrap()), (5.0, false));
    }

    #[test]
    fn an_offset_moves_only_the_reported_position() {
        let mut player = player();
        player.order(Order::Offset([0, 0, 600])).unwrap();
        assert!((player.position().z - 0.6).abs() < 1e-6);
        assert_eq!(player.body.feet[2], 0.0);
    }

    #[test]
    fn sign_orders_edit_one_side_of_the_last_sent_actor() {
        let order =
            parse_order(r#"{ message: "bds-sweep:sign 4 -59 4 1 48690a7468657265" }"#).unwrap();
        assert_eq!(
            order,
            Order::Sign(SignOrder {
                pos: [4, -59, 4],
                front: true,
                text: "Hi
there"
                    .into(),
            })
        );
        let mut player = player();
        assert!(
            player.order(order.clone()).unwrap().is_empty(),
            "no data yet"
        );
        let mut sign = nbt::Tag::Compound(vec![
            (
                "FrontText".into(),
                nbt::Tag::Compound(vec![("Text".into(), nbt::Tag::String(String::new()))]),
            ),
            (
                "BackText".into(),
                nbt::Tag::Compound(vec![("Text".into(), nbt::Tag::String("back".into()))]),
            ),
            ("LockedForEditingBy".into(), nbt::Tag::Long(-4_294_967_295)),
        ]);
        player.actors.insert([4, -59, 4], nbt::write("", &sign));
        let sent = player.order(order).unwrap();
        let McpePacketData::BlockActorDataPacket(packet) = &sent[0].data else {
            panic!("{sent:?}");
        };
        let (_, edited) = nbt::read(&packet.actor_data_tags.0).unwrap();
        *sign.get_mut("FrontText").unwrap().get_mut("Text").unwrap() = nbt::Tag::String(
            "Hi
there"
                .into(),
        );
        assert_eq!(edited, sign);
        assert_eq!(
            parse_order("bds-sweep:sign 1 2 3 0 -"),
            Some(Order::Sign(SignOrder {
                pos: [1, 2, 3],
                front: false,
                text: String::new(),
            }))
        );
    }

    #[test]
    fn use_orders_parse_and_send_a_block_click() {
        let order =
            parse_order(r#"{ message: "bds-sweep:use 3 -60 0 1 500 1000 250 12345" }"#).unwrap();
        assert_eq!(
            order,
            Order::Use(UseOrder {
                pos: [3, -60, 0],
                face: 1,
                click: [500, 1000, 250],
                target: Some(12345),
            })
        );
        let mut player = player();
        let packets = player.order(order).unwrap();
        let McpePacketData::InventoryTransactionPacket(packet) = &packets[0].data else {
            panic!("{packets:?}");
        };
        let InventoryTransactionPacketTransaction::ItemUseInventoryTransaction(click) =
            &packet.transaction
        else {
            panic!("{packet:?}");
        };
        assert_eq!(
            click.action_type,
            EnumsItemUseInventoryTransactionActionType::Place
        );
        assert_eq!(
            (click.position.x, click.position.y, click.position.z),
            (3, -60, 0)
        );
        assert_eq!(click.face, 1);
        assert_eq!(click.click_position.z, 0.25);
        assert_eq!(click.target_block_id, 12345);
    }

    #[test]
    fn orders_parse_from_chat_text() {
        assert_eq!(
            parse_order(
                r#"MessageOnly(TextPacketPayloadMessageOnly { message: "bds-sweep:mine 1 -59 0 4 0" })"#
            ),
            Some(Order::Mine(Mining {
                pos: [1, -59, 0],
                face: 4,
                predict_after: 0,
                elapsed: 0
            }))
        );
        assert_eq!(parse_order("bds-sweep:stop"), Some(Order::Stop));
        assert_eq!(parse_order("bds-sweep:mine 1 2"), None);
        assert_eq!(parse_order("hello"), None);
        assert_eq!(
            parse_order(r#"{ message: "bds-sweep:attack 4294967297" }"#),
            Some(Order::Attack(4294967297))
        );
        assert_eq!(
            parse_order(r#"{ message: "bds-sweep:interact 12" }"#),
            Some(Order::Interact(12))
        );
        assert_eq!(parse_order("bds-sweep:pause 10"), Some(Order::Pause(10)));
    }

    #[test]
    fn scripts_run_orders_and_commands_by_input_tick() {
        let steps = parse_script(
            "# arena
40 mine 1 -59 0 4 0

20 /setblock 1 -59 0 dirt
45 pause 3
50 release
51 burst 14
60 exit
",
        )
        .unwrap();
        assert_eq!(
            steps,
            [
                (20, Step::Command("/setblock 1 -59 0 dirt".into())),
                (
                    40,
                    Step::Order(Order::Mine(Mining {
                        pos: [1, -59, 0],
                        face: 4,
                        predict_after: 0,
                        elapsed: 0
                    }))
                ),
                (45, Step::Order(Order::Pause(3))),
                (50, Step::Order(Order::Release)),
                (51, Step::Order(Order::Burst(14))),
                (60, Step::Exit),
            ]
        );
        assert!(parse_script("x mine").is_err());
        assert!(parse_script("5 dance").is_err());
    }

    #[test]
    fn dimension_orders_parse_from_tellraw_text() {
        let order = |text: &str| {
            let message = format!(r#"{{"rawtext":[{{"text":"bds-sweep:{text}"}}]}}"#) + "\n";
            parse_order(&format!("{message:?}"))
        };
        for (text, expected) in [
            (
                "dimension-ack never",
                Order::DimensionAck(dimension::Answer::Never),
            ),
            (
                "dimension-ack 200",
                Order::DimensionAck(dimension::Answer::After(200)),
            ),
            ("dimension-done", Order::DimensionDone),
            ("dimension-stay on", Order::DimensionStay(true)),
            ("loading-screen off", Order::LoadingScreen(false)),
            ("screen-start", Order::Screen(true)),
            ("screen-done", Order::Screen(false)),
            ("credits-done", Order::CreditsDone),
            (
                "subchunks-in 2 1 -1 3 4 5",
                Order::SubChunks {
                    dimension: Some(2),
                    center: [1, -1, 3],
                    copies: 4,
                    entries: 5,
                },
            ),
        ] {
            assert_eq!(order(text), Some(expected), "{text}");
        }
    }

    #[test]
    fn a_pause_holds_inputs_without_advancing_the_tick() {
        let mut p = player();
        p.order(Order::Pause(2)).unwrap();
        assert_eq!(p.paused, 2);
        let McpePacketData::PlayerAuthInputPacket(input) = p.auth_input().unwrap().remove(0).data
        else {
            panic!("auth input");
        };
        assert_eq!(
            input.client_tick.inputtick, 1,
            "the order lands on the next input"
        );
    }

    #[test]
    fn a_release_sends_stop_with_the_default_position_once() {
        let mut p = player();
        p.order(Order::Release).unwrap();
        assert_eq!(p.block_actions(), [], "nothing to release");
        p.order(Order::Mine(Mining {
            pos: [1, -59, 0],
            face: 4,
            predict_after: 0,
            elapsed: 0,
        }))
        .unwrap();
        assert_eq!(
            p.block_actions()[0].player_action_type,
            EnumsPlayerActionType::StartDestroyBlock
        );
        p.order(Order::Release).unwrap();
        assert_eq!(
            p.block_actions(),
            [PlayerBlockActionData {
                player_action_type: EnumsPlayerActionType::StopDestroyBlock,
                position: BlockPos::default(),
                facing: 0,
            }]
        );
        assert_eq!(p.block_actions(), [], "the mining ended");
        p.order(Order::Burst(3)).unwrap();
        assert_eq!(p.burst, 3);
    }

    /// A stack a script puts in a slot arrives as a transaction of the server.
    #[test]
    fn a_stack_the_server_moves_is_held() {
        let mut p = player();
        synchronize(&mut p, 0, 1, Some(6));
        let stack = |count, id| CerealizerNetworkItemStackDescriptorSerializedData {
            id: 1,
            stacksize: count,
            net_id_variant: Some(id),
            ..Default::default()
        };
        p.handle(McpePacketData::InventoryTransactionPacket(
            InventoryTransactionPacket {
                transaction: InventoryTransactionPacketTransaction::NormalTransactionData(
                    NormalTransactionData {
                        actions: InventoryTransaction {
                            actions: vec![InventoryAction {
                                source: InventorySource {
                                    source_type: EnumsInventorySourceType::ContainerInventory,
                                    container_id: Some(0),
                                    bit_flags: None,
                                },
                                slot: 0,
                                from_item: stack(1, 6),
                                to_item: stack(2, 8),
                            }],
                        },
                    },
                ),
                ..Default::default()
            },
        ))
        .unwrap();
        let held = p.inventory[0].as_ref().unwrap();
        assert_eq!((held.stacksize, held.net_id_variant), (2, Some(8)));
    }

    #[test]
    fn a_claimed_speed_is_reported_and_moves_nothing() {
        let mut p = standing_player();
        let before = p.position();
        p.order(Order::ClaimSpeed(Some([0, 0, 4000]))).unwrap();
        let packets = p.auth_input().unwrap();
        let McpePacketData::PlayerAuthInputPacket(input) = &packets[0].data else {
            panic!("expected an input");
        };
        assert_eq!(input.pos_delta.z, 4.0);
        assert_eq!(p.position().z, before.z);
    }

    fn synchronize(player: &mut Player, slot: u32, count: u16, net_id: Option<i32>) {
        player
            .handle(McpePacketData::InventorySlotPacket(InventorySlotPacket {
                container_id: 0,
                slot,
                item: CerealizerNetworkItemStackDescriptorSerializedData {
                    id: 1,
                    stacksize: count,
                    net_id_variant: net_id,
                    ..Default::default()
                },
                ..Default::default()
            }))
            .unwrap();
    }

    fn open_inventory(player: &mut Player) -> Vec<McpePacket> {
        player
            .handle(McpePacketData::ContainerOpenPacket(ContainerOpenPacket {
                // Native own-inventory opening allocates a window (v5: 2),
                // distinct from the logical player inventory container 0.
                container_id: 2,
                container_type: 255,
                ..Default::default()
            }))
            .unwrap()
    }

    #[test]
    fn crafting_lays_the_grid_and_takes_the_result_in_one_packet() {
        use ItemStackRequestPacketDataRequestDataActionsItem as Action;
        let mut player = standing_player();
        for (slot, net_id) in [(2, 41), (3, 43)] {
            player.inventory[slot] = Some(CerealizerNetworkItemStackDescriptorSerializedData {
                net_id_variant: Some(net_id),
                ..Default::default()
            });
        }
        let order = parse_order("bds-sweep:craft 512 4 5 2 - 3").unwrap();
        assert_eq!(player.order(order).unwrap().len(), 1);
        let craft = player.pending_craft.take().unwrap();
        let packet = player.craft_request(&craft).unwrap();
        let McpePacketData::ItemStackRequestPacket(packet) = packet.data else {
            panic!("expected an ItemStackRequest");
        };
        let [lay, make, undo] = &packet.requests[..] else {
            panic!("three requests");
        };
        let [
            Action::PlaceActionData(first),
            Action::PlaceActionData(second),
        ] = &lay.actions[..]
        else {
            panic!("two moves into the grid");
        };
        let laid = lay.client_request_id.id;
        assert_eq!((first.source.slot, first.source.net_id_variant), (2, 41));
        assert_eq!((second.source.slot, second.source.net_id_variant), (3, 43));
        assert_eq!((first.destination.slot, second.destination.slot), (28, 30));
        let [
            Action::CraftRecipeActionData(recipe),
            Action::ConsumeActionData(_),
            Action::ConsumeActionData(used),
            Action::PlaceActionData(result),
        ] = &make.actions[..]
        else {
            panic!("craft, consume twice, take the result");
        };
        assert_eq!(recipe.recipe_net_id.raw_id, 512);
        assert_eq!((used.source.slot, used.source.net_id_variant), (30, laid));
        assert_eq!((result.source.slot, result.destination.slot), (50, 5));
        assert_eq!(result.source.net_id_variant, make.client_request_id.id);
        let [Action::PlaceActionData(one), Action::PlaceActionData(other)] = &undo.actions[..]
        else {
            panic!("two moves back");
        };
        assert_eq!((one.source.slot, other.source.slot), (28, 30));
        // To free slots: not the result's (5), not those it took from (2, 3).
        assert_eq!((one.destination.slot, other.destination.slot), (0, 1));
        assert_eq!(player.next_request_id, undo.client_request_id.id - 2);
    }

    #[test]
    fn the_client_decodes_what_an_enchant_needs() {
        for name in [
            McpePacketName::PlayerEnchantOptionsPacket,
            McpePacketName::ItemStackResponsePacket,
            McpePacketName::ContainerOpenPacket,
            McpePacketName::InventorySlotPacket,
        ] {
            assert!(player_reads(name), "{name:?}");
        }
        // The largest definition packets stay undecoded.
        assert!(!player_reads(McpePacketName::CraftingDataPacket));
    }

    #[test]
    fn an_enchant_names_the_offer_and_what_the_table_holds() {
        use ItemStackRequestPacketDataRequestDataActionsItem as Action;
        let mut player = standing_player();
        player.offers = vec![(1, 4770), (3, 4771), (7, 4772)];
        player.enchant_slots =
            HashMap::from([(ENCHANT_INPUT, (51, 1)), (ENCHANT_MATERIAL, (52, 5))]);
        let mut ask = |text: &str| {
            let Some(Order::Enchant(order)) = parse_order(text) else {
                panic!("an enchant order");
            };
            let packet = player.enchant_request(order).unwrap();
            let McpePacketData::ItemStackRequestPacket(mut packet) = packet.data else {
                panic!("expected an ItemStackRequest");
            };
            let request = packet.requests.remove(0);
            let mut consumed = Vec::new();
            let mut offer = None;
            for action in &request.actions {
                match action {
                    Action::CraftRecipeActionData(craft) => {
                        offer = Some(craft.recipe_net_id.raw_id)
                    }
                    Action::ConsumeActionData(consume) => consumed.push((
                        consume.source.slot,
                        consume.source.net_id_variant,
                        consume.amount,
                    )),
                    Action::PlaceActionData(result) => {
                        assert_eq!((result.source.slot, result.destination.slot), (50, 5));
                        assert_eq!(result.source.net_id_variant, request.client_request_id.id);
                    }
                    other => panic!("unexpected {other:?}"),
                }
            }
            (offer.unwrap(), consumed)
        };
        assert_eq!(
            ask("bds-sweep:enchant 2 3 5"),
            (4772, vec![(14, 51, 1), (15, 52, 3)])
        );
        // Without lapis the request does not name the slot.
        assert_eq!(ask("bds-sweep:enchant 1 0 5"), (4771, vec![(14, 51, 1)]));
        // Too dear at 7 levels: the first offer, for one lapis.
        assert_eq!(
            ask("bds-sweep:enchant 2 3 5 2 0"),
            (4770, vec![(14, 51, 1), (15, 52, 1)])
        );
        // The enchant used the item and one lapis: four go back.
        player.enchant_slots =
            HashMap::from([(ENCHANT_INPUT, (0, 0)), (ENCHANT_MATERIAL, (53, 4))]);
        let packet = player.enchant_take_request([6, 7]).unwrap().unwrap();
        let McpePacketData::ItemStackRequestPacket(packet) = packet.data else {
            panic!("expected an ItemStackRequest");
        };
        let [Action::PlaceActionData(back)] = &packet.requests[0].actions[..] else {
            panic!("one move");
        };
        assert_eq!((back.source.slot, back.source.net_id_variant), (15, 53));
        assert_eq!((back.destination.slot, back.amount), (7, 4));
        assert!(player.enchant_take_request([6, 7]).unwrap().is_none());
    }

    fn decoded_request(packet: &McpePacket) -> ItemStackRequestPacketDataRequestData {
        let mut wire = Vec::new();
        packet.data.encode_inner(&mut wire, 0, 0).unwrap();
        let mut input = wire.as_slice();
        let (_, data) = McpePacketData::decode_inner(&mut input, McpePacketArgs).unwrap();
        assert!(input.is_empty());
        let McpePacketData::ItemStackRequestPacket(mut request) = data else {
            panic!("expected a real ItemStackRequest packet");
        };
        assert_eq!(request.requests.len(), 1);
        request.requests.remove(0)
    }

    fn assert_drop(
        packet: &McpePacket,
        container: EnumsContainerEnumName,
        slot: u8,
        count: u8,
        net_id: i32,
    ) -> i32 {
        let request = decoded_request(packet);
        let [ItemStackRequestPacketDataRequestDataActionsItem::DropActionData(drop)] =
            request.actions.as_slice()
        else {
            panic!("expected one Drop action");
        };
        assert_eq!(drop.actiontype, EnumsItemStackRequestActionType::Drop);
        assert_eq!(drop.amount, count);
        assert_eq!(drop.source.fullcontainername.container_name, container);
        assert_eq!(drop.source.fullcontainername.dynamic_id, None);
        assert_eq!(drop.source.slot, slot);
        assert_eq!(drop.source.net_id_variant, net_id);
        assert!(
            !drop.randomly,
            "player Q is directional, not a random scatter"
        );
        assert!(
            request.client_request_id.id < 0 && request.client_request_id.id & 1 != 0,
            "BDS client ItemStackRequest IDs must be negative odd"
        );
        request.client_request_id.id
    }

    #[test]
    fn input_and_use_orders_parse_from_tellraw_text() {
        use EnumsPlayerAuthInputPacketPayloadInputData as Flag;
        let tellraw = |order: &str| {
            format!(
                "{:?}",
                format!("{{\"rawtext\":[{{\"text\":\"bds-sweep:{order}\"}}]}}\n")
            )
        };
        assert_eq!(
            parse_order(&tellraw("press startsneaking sneaking")),
            Some(Order::Press(vec![Flag::StartSneaking, Flag::Sneaking]))
        );
        assert_eq!(
            parse_order(&tellraw("hold sprinting")),
            Some(Order::Hold(vec![Flag::Sprinting]))
        );
        assert_eq!(
            parse_order(&tellraw("release sprinting")),
            Some(Order::ReleaseFlags(vec![Flag::Sprinting]))
        );
        assert_eq!(parse_order(&tellraw("use")), Some(Order::UseItem));
        // Bare `use` and `release` keep their other meanings: the item use
        // (also in a script line, with nothing after it) and the mining
        // button's release.
        assert_eq!(parse_order("bds-sweep:use"), Some(Order::UseItem));
        assert_eq!(parse_order(&tellraw("release")), Some(Order::Release));
        assert_eq!(parse_order("bds-sweep:release"), Some(Order::Release));
        assert!(matches!(
            parse_order("bds-sweep:use 1 2 3 1 500 1000 500 7"),
            Some(Order::Use(_))
        ));
        assert_eq!(parse_order("bds-sweep:use 1 2 3"), None);
        assert_eq!(parse_order(&tellraw("quit")), Some(Order::Quit));
        assert_eq!(
            parse_order(&tellraw("equip-head 3")),
            Some(Order::Equip { slot: 3, armour: 0 })
        );
        let craft = |recipe, count, to, grid: &[Option<u8>]| {
            Some(Order::Craft(CraftOrder {
                recipe,
                count,
                to,
                grid: grid.to_vec(),
            }))
        };
        // The end of the chat line sticks to a one-word order.
        assert_eq!(
            parse_order(&tellraw("close-inventory")),
            Some(Order::CloseInventory)
        );
        assert_eq!(
            parse_order(&tellraw("craft 512 4 3 0")),
            craft(512, 4, 3, &[Some(0)])
        );
        assert_eq!(
            parse_order("bds-sweep:craft 7 4 3 0 - 1"),
            craft(7, 4, 3, &[Some(0), None, Some(1)])
        );
        assert_eq!(parse_order("bds-sweep:craft 7 4 3"), None);
        assert_eq!(parse_order("bds-sweep:craft 7 4 9 0"), None);
        assert_eq!(parse_order("bds-sweep:craft 7 4 3 0 0"), None);
        let enchant = |position, lapis, to, unless| {
            Some(Order::Enchant(EnchantOrder {
                position,
                lapis,
                to,
                unless,
            }))
        };
        assert_eq!(
            parse_order(&tellraw("enchant 2 3 5")),
            enchant(2, 3, 5, None)
        );
        assert_eq!(
            parse_order("bds-sweep:enchant 2 3 5 2 0"),
            enchant(2, 3, 5, Some((2, 0)))
        );
        assert_eq!(parse_order("bds-sweep:enchant 3 3 5"), None);
        assert_eq!(
            parse_order(&tellraw("enchant-take 6 7")),
            Some(Order::EnchantTake([6, 7]))
        );
        assert_eq!(
            parse_order(&tellraw("enchant-put 0 1 5")),
            Some(Order::EnchantPut(EnchantPut {
                item: 0,
                lapis: 1,
                count: 5
            }))
        );
        assert_eq!(parse_order(&tellraw("press nothing")), None);
        assert_eq!(parse_order(&tellraw("user")), None);
    }

    #[test]
    fn held_flags_repeat_until_released_and_pressed_flags_go_once() {
        use EnumsPlayerAuthInputPacketPayloadInputData as Flag;
        let mut player = player();
        let flags = |player: &mut Player| match &player.auth_input().unwrap()[0].data {
            McpePacketData::PlayerAuthInputPacket(input) => input.input_data.clone(),
            other => panic!("expected input, got {other:?}"),
        };
        player.order(Order::Hold(vec![Flag::Sneaking])).unwrap();
        player
            .order(Order::Press(vec![Flag::StartSneaking]))
            .unwrap();
        assert_eq!(flags(&mut player), [Flag::Sneaking, Flag::StartSneaking]);
        assert_eq!(flags(&mut player), [Flag::Sneaking]);
        player
            .order(Order::ReleaseFlags(vec![Flag::Sneaking]))
            .unwrap();
        player
            .order(Order::Press(vec![Flag::StopSneaking]))
            .unwrap();
        assert_eq!(flags(&mut player), [Flag::StopSneaking]);
        assert!(flags(&mut player).is_empty());
    }

    #[test]
    fn use_sends_an_item_use_in_the_air_with_the_held_stack() {
        let mut player = player();
        synchronize(&mut player, 0, 1, Some(5));
        let packets = player.order(Order::UseItem).unwrap();
        let [packet] = packets.as_slice() else {
            panic!("expected one transaction");
        };
        let McpePacketData::InventoryTransactionPacket(transaction) = &packet.data else {
            panic!("expected InventoryTransaction");
        };
        let InventoryTransactionPacketTransaction::ItemUseInventoryTransaction(item_use) =
            &transaction.transaction
        else {
            panic!("expected an item use");
        };
        assert_eq!(
            item_use.action_type,
            EnumsItemUseInventoryTransactionActionType::Use
        );
        assert_eq!(item_use.slot, 0);
        assert_eq!(item_use.item.net_id_variant, Some(5));
    }

    #[test]
    fn drop_orders_parse_from_plugin_chat() {
        assert_eq!(
            parse_order(r#"{ message: "bds-sweep:drop hotbar 2 1" }"#),
            Some(Order::Drop(DropOrder {
                source: DropSource::Hotbar,
                slot: 2,
                count: 1
            })),
        );
        assert_eq!(
            parse_order("bds-sweep:drop inventory 9 64"),
            Some(Order::Drop(DropOrder {
                source: DropSource::Inventory,
                slot: 9,
                count: 64
            })),
        );
        assert_eq!(
            parse_order(r#"bds-sweep:close-inventory""#),
            Some(Order::CloseInventory)
        );
        assert_eq!(parse_order("bds-sweep:drop cursor 0 1"), None);
        assert_eq!(parse_order("bds-sweep:drop hotbar 0"), None);
        assert_eq!(parse_order("bds-sweep:drop hotbar -1 1"), None);
    }

    #[test]
    fn closed_hotbar_q_and_ctrl_q_use_authoritative_stack() {
        for count in [1, 64] {
            let mut player = player();
            synchronize(&mut player, 2, 64, Some(12345));
            let packets = player
                .order(Order::Drop(DropOrder {
                    source: DropSource::Hotbar,
                    slot: 2,
                    count,
                }))
                .unwrap();
            let [equipment, request] = packets.as_slice() else {
                panic!(
                    "closed hotbar drop should select its slot then request Drop, never open a screen"
                );
            };
            let McpePacketData::MobEquipmentPacket(equipment) = &equipment.data else {
                panic!("expected slot selection");
            };
            assert_eq!(equipment.slot, 2);
            assert_eq!(equipment.selected_slot, 2);
            assert_eq!(equipment.item.net_id_variant, Some(12345));
            assert_eq!(equipment.item.stacksize, 64);
            assert_eq!(
                assert_drop(
                    request,
                    EnumsContainerEnumName::HotbarContainer,
                    2,
                    count,
                    12345
                ),
                -1
            );
            assert!(player.inventory_window.is_none());
            assert!(player.pending_drop.is_none());
        }
    }

    #[test]
    fn inventory_q_and_ctrl_q_wait_for_open_and_use_latest_net_id() {
        for count in [1, 64] {
            let mut player = player();
            synchronize(&mut player, 9, 64, Some(41));
            let packets = player
                .order(Order::Drop(DropOrder {
                    source: DropSource::Inventory,
                    slot: 9,
                    count,
                }))
                .unwrap();
            let [open] = packets.as_slice() else {
                panic!("only OpenInventory may precede the server acknowledgement");
            };
            let McpePacketData::InteractPacket(open) = &open.data else {
                panic!("expected Interact");
            };
            assert_eq!(open.action, EnumsInteractPacketPayloadAction::OpenInventory);
            assert_eq!(open.target_runtime_id.actor_runtime_id, player.runtime_id);
            synchronize(&mut player, 9, 64, Some(9876));
            let packets = open_inventory(&mut player);
            assert_eq!(packets.len(), 1);
            assert_eq!(
                assert_drop(
                    &packets[0],
                    EnumsContainerEnumName::InventoryContainer,
                    9,
                    count,
                    9876
                ),
                -1
            );
            assert_eq!(player.inventory_window, Some((2, 255)));
            let closed = player.order(Order::CloseInventory).unwrap();
            let [close] = closed.as_slice() else {
                panic!("expected one close");
            };
            let McpePacketData::ContainerClosePacket(close) = &close.data else {
                panic!("expected ContainerClose");
            };
            assert_eq!((close.container_id, close.container_type), (2, 255));
            assert!(!close.server_initiated_close);
            assert!(player.inventory_window.is_none());
            assert!(player.order(Order::CloseInventory).unwrap().is_empty());
        }
    }

    #[test]
    fn pending_inventory_drop_rejects_overlap_and_revalidates_server_slot() {
        let mut player = player();
        synchronize(&mut player, 9, 64, Some(71));
        let drop = Order::Drop(DropOrder {
            source: DropSource::Inventory,
            slot: 9,
            count: 64,
        });
        player.order(drop.clone()).unwrap();
        assert!(player.order(drop).is_err());
        assert!(player.order(Order::CloseInventory).is_err());
        synchronize(&mut player, 9, 1, Some(72));
        assert!(
            player
                .handle(McpePacketData::ContainerOpenPacket(ContainerOpenPacket {
                    container_id: 2,
                    container_type: 255,
                    ..Default::default()
                }))
                .is_err()
        );
        assert_eq!(
            player.next_request_id, -1,
            "failed pending Drop must not consume an ID or send a request"
        );
    }

    #[test]
    fn already_open_inventory_uses_latest_slot_without_reopening() {
        let mut player = player();
        synchronize(&mut player, 9, 64, Some(71));
        open_inventory(&mut player);
        synchronize(&mut player, 9, 63, Some(72));
        let packets = player
            .order(Order::Drop(DropOrder {
                source: DropSource::Inventory,
                slot: 9,
                count: 1,
            }))
            .unwrap();
        let [request] = packets.as_slice() else {
            panic!("already open inventory must not send another Interact");
        };
        assert_drop(
            request,
            EnumsContainerEnumName::InventoryContainer,
            9,
            1,
            72,
        );
        assert_eq!(player.inventory_window, Some((2, 255)));
    }

    #[test]
    fn hotbar_drop_closes_open_screen_before_request_and_ids_advance() {
        let mut player = player();
        synchronize(&mut player, 0, 64, Some(71));
        open_inventory(&mut player);
        let drop = Order::Drop(DropOrder {
            source: DropSource::Hotbar,
            slot: 0,
            count: 1,
        });
        let packets = player.order(drop.clone()).unwrap();
        let [close, request] = packets.as_slice() else {
            panic!("expected close before Drop");
        };
        assert!(matches!(
            &close.data,
            McpePacketData::ContainerClosePacket(_)
        ));
        assert_eq!(
            assert_drop(request, EnumsContainerEnumName::HotbarContainer, 0, 1, 71),
            -1
        );
        let next = player.order(drop).unwrap();
        assert_eq!(next.len(), 1);
        assert_eq!(
            assert_drop(&next[0], EnumsContainerEnumName::HotbarContainer, 0, 1, 71),
            -3
        );
    }

    #[test]
    fn full_content_and_slot_updates_replace_authoritative_inventory() {
        let mut player = player();
        synchronize(&mut player, 0, 64, Some(100));
        synchronize(&mut player, 9, 64, Some(101));
        player
            .handle(McpePacketData::InventoryContentPacket(
                InventoryContentPacket {
                    container_id: 0,
                    slots: vec![CerealizerNetworkItemStackDescriptorSerializedData {
                        id: 1,
                        stacksize: 7,
                        net_id_variant: Some(999),
                        ..Default::default()
                    }],
                    ..Default::default()
                },
            ))
            .unwrap();
        let packets = player
            .order(Order::Drop(DropOrder {
                source: DropSource::Hotbar,
                slot: 0,
                count: 7,
            }))
            .unwrap();
        assert_drop(
            &packets[0],
            EnumsContainerEnumName::HotbarContainer,
            0,
            7,
            999,
        );
        assert!(
            player
                .order(Order::Drop(DropOrder {
                    source: DropSource::Inventory,
                    slot: 9,
                    count: 1,
                }))
                .is_err()
        );
        synchronize(&mut player, 0, 5, Some(1000));
        let packets = player
            .order(Order::Drop(DropOrder {
                source: DropSource::Hotbar,
                slot: 0,
                count: 5,
            }))
            .unwrap();
        assert_drop(
            &packets[0],
            EnumsContainerEnumName::HotbarContainer,
            0,
            5,
            1000,
        );
    }

    #[test]
    fn drop_rejects_unknown_empty_or_idless_slots_and_invalid_counts() {
        let mut player = player();
        let drop = |slot, count| {
            Order::Drop(DropOrder {
                source: DropSource::Hotbar,
                slot,
                count,
            })
        };
        assert!(player.order(drop(0, 1)).is_err());
        for net_id in [None, Some(0), Some(-1)] {
            synchronize(&mut player, 0, 64, net_id);
            assert!(player.order(drop(0, 1)).is_err());
        }
        synchronize(&mut player, 0, 0, Some(1));
        assert!(player.order(drop(0, 1)).is_err());
        synchronize(&mut player, 0, 3, Some(1));
        assert!(player.order(drop(0, 0)).is_err());
        assert!(player.order(drop(0, 4)).is_err());
        assert!(player.order(drop(9, 1)).is_err());
        assert!(
            player
                .order(Order::Drop(DropOrder {
                    source: DropSource::Inventory,
                    slot: 36,
                    count: 1,
                }))
                .is_err()
        );
        assert_eq!(player.next_request_id, -1);
        assert!(player.pending_drop.is_none());
    }

    #[test]
    fn mining_sends_start_continue_then_predict() {
        let mut player = player();
        player
            .order(parse_order("bds-sweep:mine 1 -59 0 4 3").unwrap())
            .unwrap();
        let kinds: Vec<_> = (0..5)
            .map(|_| {
                player
                    .block_actions()
                    .iter()
                    .map(|a| a.player_action_type)
                    .collect::<Vec<_>>()
            })
            .collect();
        use EnumsPlayerActionType::*;
        assert_eq!(
            kinds,
            [
                vec![StartDestroyBlock],
                vec![ContinueDestroyBlock],
                vec![ContinueDestroyBlock],
                vec![PredictDestroyBlock],
                vec![],
            ]
        );
    }

    #[test]
    fn stop_aborts_once() {
        let mut player = player();
        player
            .order(parse_order("bds-sweep:mine 1 -59 0 4 0").unwrap())
            .unwrap();
        player.block_actions();
        player.order(Order::Stop).unwrap();
        let actions = player.block_actions();
        assert_eq!(actions.len(), 1);
        assert_eq!(
            actions[0].player_action_type,
            EnumsPlayerActionType::AbortDestroyBlock
        );
        assert!(player.block_actions().is_empty());
    }

    /// A player standing on a stone floor at y -61 (feet at -60), with the
    /// sub-chunks around it known.
    fn standing_player() -> Player {
        let mut player = player();
        // Stone from y -64 up to -61 (the floor's top at -60) around the
        // origin, air above.
        let stone = unastar_data::blocks::get("minecraft:stone")
            .unwrap()
            .min_state_id;
        let floor = (-32..32).flat_map(|x| {
            (-32..32).flat_map(move |z| (-64..-60).map(move |y| ([x, y, z], stone, 0)))
        });
        player.world = world::World::with_blocks(floor, 2).unwrap();
        player.body.feet = [0.5, -60.0, 0.5];
        player.body.on_ground = true;
        player
    }

    fn input(player: &mut Player) -> PlayerAuthInputPacket {
        match player.auth_input().unwrap().remove(0).data {
            McpePacketData::PlayerAuthInputPacket(input) => *input,
            other => panic!("expected input, got {other:?}"),
        }
    }

    fn item_use(packet: &McpePacket) -> ItemUseInventoryTransaction {
        let McpePacketData::InventoryTransactionPacket(packet) = &packet.data else {
            panic!("inventory transaction");
        };
        let InventoryTransactionPacketTransaction::ItemUseInventoryTransaction(item_use) =
            &packet.transaction
        else {
            panic!("item use");
        };
        (**item_use).clone()
    }

    #[test]
    fn item_use_orders_parse_from_scripts_and_chat() {
        use EnumsPlayerAuthInputPacketPayloadInputData as Flag;
        for (text, order) in [
            ("bds-sweep:jab", Order::Jab),
            ("bds-sweep:jab-input", Order::JabInput),
            ("bds-sweep:swing", Order::Swing),
            ("bds-sweep:animate", Order::Animate),
            ("bds-sweep:missed-swing", Order::MissedSwing),
            (r#"{ message: "bds-sweep:use" }"#, Order::UseItem),
            ("bds-sweep:release-item", Order::ReleaseItem),
            (
                r#"{ message: "bds-sweep:release-item" }"#,
                Order::ReleaseItem,
            ),
            ("bds-sweep:consume", Order::Consume),
            ("bds-sweep:stop-sleeping", Order::StopSleeping),
            ("bds-sweep:select 3", Order::Select(3)),
            (
                "bds-sweep:use-on 1 -59 0 1",
                Order::Use(UseOrder {
                    pos: [1, -59, 0],
                    face: 1,
                    click: [500, 1000, 500],
                    target: None,
                }),
            ),
            (
                "bds-sweep:flags startgliding,Jumpdown",
                Order::Press(vec![Flag::StartGliding, Flag::JumpDown]),
            ),
            ("bds-sweep:held-flags none", Order::HeldFlags(Vec::new())),
            (
                "bds-sweep:action creative-destroy 1 -59 0 1",
                Order::Action(EnumsPlayerActionType::CreativeDestroyBlock, [1, -59, 0], 1),
            ),
            (
                r#"{ message: "bds-sweep:attack-named front" }"#,
                Order::AttackNamed("front".into()),
            ),
            (
                r#"{ message: "bds-sweep:interact-named sheep1" }"#,
                Order::InteractNamed("sheep1".into()),
            ),
        ] {
            assert_eq!(parse_order(text), Some(order), "{text}");
        }
        assert_eq!(parse_order("bds-sweep:select 9"), None);
        assert_eq!(parse_order("bds-sweep:use-on 1 2 3 6"), None);
        let Some(Order::Use(at)) = parse_order("bds-sweep:use-at 1 -59 0 3 500 250 1000 ;") else {
            panic!("a click at a point");
        };
        assert_eq!((at.click, at.target), ([500, 250, 1000], None));
        assert_eq!(
            parse_order("bds-sweep:pick 1 -59 -3 1 ;"),
            Some(Order::Pick([1, -59, -3], true))
        );
    }

    #[test]
    fn item_use_orders_send_vanilla_shaped_transactions() {
        use EnumsPlayerAuthInputPacketPayloadInputData as Flag;
        let mut p = standing_player();
        synchronize(&mut p, 2, 1, Some(7));
        p.order(Order::Select(2)).unwrap();
        let jab = item_use(&p.order(Order::Jab).unwrap()[0]);
        assert_eq!(
            jab.action_type,
            EnumsItemUseInventoryTransactionActionType::UseAsAttack
        );
        assert_eq!((jab.slot, jab.item.net_id_variant), (2, Some(7)));
        let used = item_use(&p.order(Order::UseItem).unwrap()[0]);
        assert_eq!(
            used.action_type,
            EnumsItemUseInventoryTransactionActionType::Use
        );
        assert!(
            input(&mut p).input_data.contains(&Flag::StartUsingItem),
            "the next input starts using the item"
        );
        assert!(
            !input(&mut p).input_data.contains(&Flag::StartUsingItem),
            "pressed flags last one input"
        );
        p.order(Order::JabInput).unwrap();
        let packed = input(&mut p);
        assert!(packed.input_data.contains(&Flag::PerformItemInteraction));
        assert_eq!(
            packed
                .item_use_transaction
                .unwrap()
                .item_use_transaction
                .action_type,
            EnumsItemUseInventoryTransactionActionType::UseAsAttack
        );
        let stone = p.world.block([1, -61, 0]).unwrap().network_hash();
        let order = parse_order("bds-sweep:use-on 1 -61 0 1").unwrap();
        let on = item_use(&p.order(order).unwrap()[0]);
        assert_eq!(
            on.action_type,
            EnumsItemUseInventoryTransactionActionType::Place
        );
        assert_eq!((on.face, on.target_block_id), (1, stone));
        assert_eq!(on.click_position.y, 1.0);
    }

    #[test]
    fn movement_orders_parse_from_tellraw_text() {
        let tellraw = |order: &str| {
            format!(
                "{:?}",
                format!("{{\"rawtext\":[{{\"text\":\"bds-sweep:{order}\"}}]}}\n")
            )
        };
        assert_eq!(
            parse_order(&tellraw("move 1 -0.5")),
            Some(Order::Move {
                forward: 1.0,
                strafe: -0.5
            })
        );
        assert_eq!(parse_order(&tellraw("move 2 0")), None);
        assert_eq!(
            parse_order(&tellraw("look -90 30.5")),
            Some(Order::Look {
                yaw: -90.0,
                pitch: 30.5
            })
        );
        assert_eq!(parse_order(&tellraw("look 0 91")), None);
        assert_eq!(
            parse_order(&tellraw("sprint on")),
            Some(Order::Sprint(true))
        );
        assert_eq!(
            parse_order(&tellraw("sneak off")),
            Some(Order::Sneak(false))
        );
        assert_eq!(parse_order(&tellraw("jump")), Some(Order::Jump(1)));
        assert_eq!(parse_order(&tellraw("jump 40")), Some(Order::Jump(40)));
        assert_eq!(parse_order(&tellraw("glide")), Some(Order::Glide));
        assert_eq!(
            parse_order(&tellraw("equip-feet 2")),
            Some(Order::Equip { slot: 2, armour: 3 })
        );
    }

    #[test]
    fn walking_reports_keys_position_and_velocity_like_a_vanilla_client() {
        use EnumsPlayerAuthInputPacketPayloadInputData as Flag;
        let mut player = standing_player();
        // At rest on the floor: the eyes 1.62001 up, gravity's -0.0784.
        input(&mut player);
        let still = input(&mut player);
        assert_eq!(still.position.y, -60.0 + 1.620_01);
        assert_eq!(still.pos_delta.y, -0.0784);
        assert_eq!(still.input_data, [Flag::VerticalCollision]);
        player
            .order(Order::Move {
                forward: 1.0,
                strafe: 0.0,
            })
            .unwrap();
        player.order(Order::Sneak(true)).unwrap();
        let first = input(&mut player);
        assert_eq!(
            first.input_data,
            [
                Flag::Up,
                Flag::SneakDown,
                Flag::SneakCurrentRaw,
                Flag::Sneaking,
                Flag::StartSneaking,
                Flag::SneakPressedRaw,
                Flag::VerticalCollision
            ]
        );
        // The keys as pressed: BDS applies the sneak's 0.3 itself.
        assert_eq!(first.move_vector.y, 1.0);
        assert_eq!(first.raw_move_vector.y, 1.0);
        assert!((first.position.z - (0.5 + 0.1 * 0.98 * 0.3)).abs() < 1e-6);
    }

    #[test]
    fn a_teleport_rests_the_next_input_and_acknowledges_it() {
        use EnumsPlayerAuthInputPacketPayloadInputData as Flag;
        let mut player = standing_player();
        input(&mut player);
        let last = player.tick;
        player
            .handle(McpePacketData::MovePlayerPacket(
                jolyne::valentine::MovePlayerPacket {
                    player_runtime_id: ActorRuntimeId {
                        actor_runtime_id: player.runtime_id,
                    },
                    position: Vec3 {
                        x: 0.5,
                        y: -40.0 + 1.620_01,
                        z: 0.5,
                    },
                    on_ground: true,
                    tick: PlayerInputTick { inputtick: last },
                    ..Default::default()
                },
            ))
            .unwrap();
        // The first input after it stays at the destination at rest.
        let rest = input(&mut player);
        assert_eq!(rest.position.y, -40.0 + 1.620_01);
        assert_eq!(rest.pos_delta.y, 0.0);
        assert!(rest.input_data.contains(&Flag::HandledTeleport));
        // Then it falls.
        let next = input(&mut player);
        assert_eq!(next.position.y, -40.0 + 1.620_01);
        assert_eq!(next.pos_delta.y, -0.0784);
        let falling = input(&mut player);
        assert!(falling.position.y < -40.0 + 1.620_01);
        assert!(!falling.input_data.contains(&Flag::HandledTeleport));
    }

    #[test]
    fn a_correction_rewinds_to_its_tick_and_replays_the_later_inputs() {
        let mut player = standing_player();
        player
            .order(Order::Move {
                forward: 1.0,
                strafe: 0.0,
            })
            .unwrap();
        for _ in 0..5 {
            input(&mut player);
        }
        let corrected_tick = player.tick - 2;
        let before = player.body;
        player
            .handle(McpePacketData::CorrectPlayerMovePredictionPacket(
                jolyne::valentine::CorrectPlayerMovePredictionPacket {
                    pos: Vec3 {
                        x: 0.5,
                        y: -60.0 + 1.620_01,
                        z: 0.0,
                    },
                    pos_delta: Vec3::default(),
                    on_ground: true,
                    tick: PlayerInputTick {
                        inputtick: corrected_tick,
                    },
                    ..Default::default()
                },
            ))
            .unwrap();
        assert_eq!(player.corrections, 1);
        // Two inputs replayed from rest at z 0: well short of where it was.
        assert!(player.body.feet[2] > 0.0 && player.body.feet[2] < before.feet[2] - 0.5);
        assert_eq!(player.history.len(), 5);
    }
}
