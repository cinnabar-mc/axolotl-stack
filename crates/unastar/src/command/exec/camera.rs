//! `/camera`, `/aimassist` and `/controlscheme`: camera instructions to
//! players.
//!
//! Measured on BDS 1.26.51 (command capture, `camera` segment):
//!
//! - every form answers `commands.camera.success [names]` and sends one
//!   `CameraInstruction` per player; `set` names its preset by index in the
//!   join's `CameraPresets` ([`PRESETS`]), an unknown name answers
//!   `commands.camera.unknown.preset`; `pos`/`facing` positions resolve like
//!   `/tp`'s (integer x/z centred), `facing <entity>` looks at the middle of
//!   its collision box; `default` also sets "remove ignore starting values";
//! - `fade` times must be within 0-10 s (`commands.camera.invalid.time`) and
//!   colours 0-255 (`commands.camera.invalid.color`), sent as fractions of
//!   255; `fov_set` takes any value;
//! - `target_entity` and `play_spline` need the free camera
//!   (`commands.generic.wrongTargetCamera` otherwise); a spline no pack brings
//!   answers `commands.camera.invalid` (a name without namespace also logs
//!   `[Camera] Namespace required for category: NAME`);
//! - `clear` resets the camera, and the control scheme too when one was
//!   ever set;
//! - `/controlscheme set` works only on the free, fixed boom and follow orbit
//!   cameras; `clear` sends `LockedPlayerRelativeStrafe` once a scheme was
//!   ever set; otherwise both answer `commands.controlscheme.failed [names]`;
//! - `/aimassist clear` sends the default settings (30°, 45°, 5.7 blocks,
//!   angle mode); `set` validates the preset (`error.unknownPreset`), the
//!   angles (10-90°) and the distance (1-16), then answers the *successful*
//!   `commands.aimassist.unsupportedCameraType` for a client that reported no
//!   camera with aim assist, as the capture's never did.
//!
//! A client reports its camera with `ClientCameraAimAssist`: the preset it uses
//! and whether that allows aim assist. The server looks the preset up and, if it
//! has an `aim_assist` of its own, switches that on (Mojang's protocol docs).
//! While it is on it counts instead of what `/aimassist` set (Microsoft's guide).
//! Not measured, so provisional: that the report's flag is what `/aimassist`
//! asks for; that of several players those without such a camera are passed
//! over; and what `play_spline` sends beside the name of the spline.

use crate::command::Args;
use crate::command::prelude::*;
use crate::entity::components::{Player, PlayerSession};
use crate::registry::cameras::{
    AimSettings, Cameras, FIXED_BOOM, FOLLOW_ORBIT, FREE, THIRD_PERSON,
};
use jolyne::valentine::types::{
    CameraInstruction, CameraInstructionOptionsAttachToEntityInstruction,
    CameraInstructionOptionsFadeInstruction, CameraInstructionOptionsFadeInstructionColorOption,
    CameraInstructionOptionsFadeInstructionTimeOption, CameraInstructionOptionsFovInstruction,
    CameraInstructionOptionsSetInstruction, CameraInstructionOptionsSetInstructionEaseOption,
    CameraInstructionOptionsSetInstructionEntityOffsetOption,
    CameraInstructionOptionsSetInstructionFacingOption,
    CameraInstructionOptionsSetInstructionPosOption,
    CameraInstructionOptionsSetInstructionRotOption,
    CameraInstructionOptionsSetInstructionViewOffsetOption,
    CameraInstructionOptionsSplineInstruction,
    CameraInstructionOptionsSplineInstructionSplineProgressOption as SplineProgress,
    CameraInstructionOptionsSplineInstructionSplineRotationOption as SplineRotation,
    CameraInstructionOptionsTargetInstruction, EnumsCameraAimAssistPacketPayloadAction,
    EnumsCameraAimAssistPacketPayloadTargetMode, EnumsClientCameraAimAssistPacketAction,
    EnumsControlSchemeScheme, SharedTypesv1260CameraSplineDefinition as SplineDefinition, Vec2,
    Vec3,
};
use jolyne::valentine::{
    CameraAimAssistPacket, CameraInstructionPacket, ClientCameraAimAssistPacket,
    ClientboundControlSchemeSetPacket,
};

/// What a player's camera was last told: the preset `/camera set` chose (none
/// after `clear`) and whether a control scheme was ever set. And its aim assist.
#[derive(bevy_ecs::prelude::Component, Debug, Clone, Default, PartialEq)]
pub struct CameraState {
    pub preset: Option<usize>,
    pub control_scheme: bool,
    aim: Aim,
}

/// A player's aim assist, which its client carries out.
#[derive(Debug, Clone, Default, PartialEq)]
struct Aim {
    /// The client uses a camera that allows it.
    allowed: bool,
    /// The preset it uses, when that switches on its own.
    preset: Option<usize>,
    /// What `/aimassist set` said last.
    set: Option<AimSettings>,
    /// What the client was told last.
    told: Option<AimSettings>,
}

impl Aim {
    /// What the client is to be told, if that is not what it was told last.
    fn news(&mut self, cameras: &Cameras) -> Option<CameraAimAssistPacket> {
        let own = self.preset.and_then(|preset| cameras.aim(preset));
        let now = own.or(self.set.as_ref()).filter(|_| self.allowed).cloned();
        if now == self.told {
            return None;
        }
        self.told = now;
        Some(self.told.as_ref().map_or_else(aim_cleared, aim_packet))
    }
}

fn aim_packet(settings: &AimSettings) -> CameraAimAssistPacket {
    CameraAimAssistPacket {
        preset_id: (&*settings.preset).into(),
        view_angle: Vec2 {
            x: settings.angle[0],
            y: settings.angle[1],
        },
        distance: settings.distance,
        target_mode: if settings.by_distance {
            EnumsCameraAimAssistPacketPayloadTargetMode::Distance
        } else {
            EnumsCameraAimAssistPacketPayloadTargetMode::Angle
        },
        action: EnumsCameraAimAssistPacketPayloadAction::Set,
        show_debug_render: false,
    }
}

/// What BDS 1.26.51 sends to take aim assist away.
fn aim_cleared() -> CameraAimAssistPacket {
    CameraAimAssistPacket {
        preset_id: "".into(),
        action: EnumsCameraAimAssistPacketPayloadAction::Clear,
        ..aim_packet(&AimSettings::default())
    }
}

/// `player`'s client says which camera it uses. It chooses among the presets the
/// server has and gets back the settings that preset has, nothing else.
pub(crate) fn camera_reported(
    world: &mut World,
    player: Entity,
    report: &ClientCameraAimAssistPacket,
) {
    use EnumsClientCameraAimAssistPacketAction as Action;
    let cameras = Cameras::of(world);
    let preset = cameras.preset(&report.camera_preset_id);
    let mut state = world
        .get::<CameraState>(player)
        .cloned()
        .unwrap_or_default();
    match report.action {
        Action::SetFromCameraPreset => {
            // The answer BDS gives for the others names the four that have it.
            let root = preset.and_then(|preset| cameras.root(preset));
            let has_it = root
                .is_none_or(|root| matches!(root, FIXED_BOOM | FOLLOW_ORBIT | FREE | THIRD_PERSON));
            state.aim.allowed = report.allowaimassist && has_it;
            state.aim.preset = preset.filter(|preset| cameras.aim(*preset).is_some());
        }
        Action::Clear => {
            state.aim.allowed = report.allowaimassist;
            state.aim.preset = None;
        }
        Action::Unknown(_) => return,
    }
    if world.get::<CameraState>(player) == Some(&state) {
        return;
    }
    let news = state.aim.news(&cameras);
    let Ok(mut entity) = world.get_entity_mut(player) else {
        return;
    };
    entity.insert(state);
    if let (Some(news), Some(session)) = (news, entity.get::<PlayerSession>()) {
        let _ = session.send(news.into());
    }
}

fn state(ctx: &CommandContext<'_>, player: ActorRef) -> CameraState {
    ctx.get::<CameraState>(player).cloned().unwrap_or_default()
}

fn set_state(ctx: &mut CommandContext<'_>, player: ActorRef, state: CameraState) {
    ctx.at(player, |world, player| {
        world.entity_mut(player).insert(state);
    });
}

/// `/camera`: its 41 overloads share parameter names, so it reads them by
/// name rather than through one variant per overload.
pub fn run_camera(ctx: &mut CommandContext<'_>, args: &Args) -> CommandResult {
    let target: Target = args.get("players").expect("players is required");
    let players = ctx.players(Some(&target))?;
    let cameras = Cameras::of(ctx.world);
    let mut instruction = CameraInstruction::default();
    let mut new_preset = None;
    if args.has("set") {
        let preset: SoftEnumValue = args.get("preset").expect("preset is required");
        let Some(index) = cameras.preset(&preset) else {
            return failure!("commands.camera.unknown.preset");
        };
        new_preset = Some(index);
        instruction.set = Some(set_instruction(ctx, args, index)?);
    } else if args.has("clear") {
        instruction.clear = Some(true);
    } else if args.has("fade") {
        instruction.fade = Some(fade_instruction(args)?);
    } else if args.has("fov_set") || args.has("fov_clear") {
        let clear = args.has("fov_clear");
        instruction.field_of_view = Some(CameraInstructionOptionsFovInstruction {
            fieldof_view: if clear {
                0.0
            } else {
                args.get("fov_value").unwrap_or_default()
            },
            fov_ease_time: args.get("fovEaseTime").unwrap_or(0.0),
            fov_ease_type: args
                .get::<EnumValue>("fovEaseType")
                .map_or("linear", |easing| easing.0)
                .into(),
            fieldof_view_clear: clear,
        });
    } else if args.has("attach_to_entity") {
        let entity: Target = args.get("entity").expect("entity is required");
        let entity = ctx.entity(Some(&entity))?;
        instruction.attach_to_entity = Some(CameraInstructionOptionsAttachToEntityInstruction {
            entity_actor_id: unique_id(ctx, entity),
        });
    } else if args.has("detach_from_entity") {
        instruction.detach_from_entity = Some(true);
    } else if args.has("removeTarget") {
        instruction.remove_target = Some(true);
    } else if args.has("targetEntity") {
        require_free_camera(ctx, &players)?;
        let entity: Target = args.get("entity").expect("entity is required");
        let entity = ctx.entity(Some(&entity))?;
        let offset = args.has("targetCenterOffset").then(|| Vec3 {
            x: args.get("xTargetCenterOffset").unwrap_or_default(),
            y: args.get("yTargetCenterOffset").unwrap_or_default(),
            z: args.get("zTargetCenterOffset").unwrap_or_default(),
        });
        instruction.target = Some(CameraInstructionOptionsTargetInstruction {
            target_center_offset: offset,
            target_actor_id: unique_id(ctx, entity),
        });
    } else if args.has("play_spline") {
        require_free_camera(ctx, &players)?;
        let name: Text = args.get("name").expect("name is required");
        if !name.contains(':') {
            ctx.console_note(
                true,
                format!("[Camera] Namespace required for category: {}\n\n", &*name),
            );
        }
        let Some(spline) = cameras.spline(&name) else {
            return failure!("commands.camera.invalid");
        };
        instruction.spline = Some(spline_instruction(spline));
    } else {
        return failure!("commands.camera.invalid");
    }
    for &player in &players {
        let mut camera = state(ctx, player);
        ctx.send(
            player,
            CameraInstructionPacket {
                camera_instruction: instruction.clone(),
            },
        );
        if let Some(index) = new_preset {
            camera.preset = Some(index);
        } else if instruction.clear.is_some() {
            camera.preset = None;
            if camera.control_scheme {
                ctx.send(
                    player,
                    scheme_packet(EnumsControlSchemeScheme::LockedPlayerRelativeStrafe),
                );
            }
        }
        set_state(ctx, player, camera);
    }
    Ok(CommandOutput::success(
        "commands.camera.success",
        vec![ctx.names(&players)],
    ))
}

/// The camera of the game a player looks through, when `/camera` chose one.
fn root(cameras: &Cameras, state: &CameraState) -> Option<usize> {
    cameras.root(state.preset?)
}

/// The spline as the client was sent it in the join. It is told to take that one,
/// by its name; the rest repeats it.
fn spline_instruction(spline: &SplineDefinition) -> CameraInstructionOptionsSplineInstruction {
    let linear = || "linear".into();
    CameraInstructionOptionsSplineInstruction {
        total_time: spline.total_time,
        type_: u8::from(&*spline.spline_type == "linear"),
        curve: spline
            .control_points
            .iter()
            .map(|point| point.position.clone())
            .collect(),
        progress_key_frames: spline
            .progress_key_frames
            .iter()
            .map(|frame| SplineProgress {
                keyframevalue: frame.progress,
                keyframetime: frame.time,
                keyframeeasingfunc: frame.easing.clone().unwrap_or_else(linear),
            })
            .collect(),
        rotation_option: spline
            .rotation_key_frames
            .iter()
            .map(|frame| SplineRotation {
                keyframevalue: frame.rotation.clone(),
                keyframetime: frame.time,
                keyframeeasingfunc: frame.easing.clone().unwrap_or_else(linear),
            })
            .collect(),
        spline_identifier: spline.name.clone(),
        load_from_json: true,
    }
}

fn require_free_camera(
    ctx: &CommandContext<'_>,
    players: &[ActorRef],
) -> Result<(), CommandOutput> {
    let cameras = Cameras::of(ctx.world);
    if players
        .iter()
        .all(|&player| root(&cameras, &state(ctx, player)) == Some(FREE))
    {
        Ok(())
    } else {
        Err(CommandOutput::failure(
            "commands.generic.wrongTargetCamera",
            vec![],
        ))
    }
}

fn set_instruction(
    ctx: &mut CommandContext<'_>,
    args: &Args,
    preset: usize,
) -> Result<CameraInstructionOptionsSetInstruction, CommandOutput> {
    let default = args.has("default");
    let ease = args
        .has("ease")
        .then(|| CameraInstructionOptionsSetInstructionEaseOption {
            type_: easing_index(ctx, args.get::<EnumValue>("easeType")),
            time: args.get("easeTime").unwrap_or_default(),
        });
    let pos = args.get::<CommandPosition>("position").map(|position| {
        CameraInstructionOptionsSetInstructionPosOption {
            pos: vec3(ctx.position(Some(position))),
        }
    });
    let rot = args.has("rot").then(|| {
        let (yaw, pitch) = ctx.rotation(args.get("yRot"), args.get("xRot"));
        CameraInstructionOptionsSetInstructionRotOption { x: pitch, y: yaw }
    });
    let facing = if let Some(target) = args.get::<Target>("lookAtEntity") {
        let entity = ctx.entity(Some(&target))?;
        let feet = ctx.feet(entity).unwrap_or_default();
        Some(feet + DVec3::Y * collision_height(ctx, entity) / 2.0)
    } else {
        args.get::<CommandPosition>("lookAtPosition")
            .map(|position| ctx.position(Some(position)))
    };
    Ok(CameraInstructionOptionsSetInstruction {
        preset: preset as u32,
        ease,
        pos,
        rot,
        facing: facing
            .map(|at| CameraInstructionOptionsSetInstructionFacingOption { pos: vec3(at) }),
        view_offset: args.has("view_offset").then(|| {
            CameraInstructionOptionsSetInstructionViewOffsetOption {
                x: args.get("xViewOffset").unwrap_or_default(),
                y: args.get("yViewOffset").unwrap_or_default(),
            }
        }),
        entity_offset: args.has("entity_offset").then(|| {
            CameraInstructionOptionsSetInstructionEntityOffsetOption {
                entity_offset_x: args.get("xEntityOffset").unwrap_or_default(),
                entity_offset_y: args.get("yEntityOffset").unwrap_or_default(),
                entity_offset_z: args.get("zEntityOffset").unwrap_or_default(),
            }
        }),
        default: default.then_some(true),
        remove_ignore_starting_values_component: default,
    })
}

fn fade_instruction(args: &Args) -> Result<CameraInstructionOptionsFadeInstruction, CommandOutput> {
    let time = if args.has("time") {
        let times: [f32; 3] = [
            args.get("fadeInSeconds").unwrap_or_default(),
            args.get("holdSeconds").unwrap_or_default(),
            args.get("fadeOutSeconds").unwrap_or_default(),
        ];
        if times.iter().any(|t| !(0.0..=10.0).contains(t)) {
            return Err(CommandOutput::failure(
                "commands.camera.invalid.time",
                vec![],
            ));
        }
        Some(CameraInstructionOptionsFadeInstructionTimeOption {
            fade_in_time: times[0],
            hold_time: times[1],
            fade_out_time: times[2],
        })
    } else {
        None
    };
    let color = if args.has("color") {
        let rgb: [i32; 3] = [
            args.get("red").unwrap_or_default(),
            args.get("green").unwrap_or_default(),
            args.get("blue").unwrap_or_default(),
        ];
        if rgb.iter().any(|c| !(0..=255).contains(c)) {
            return Err(CommandOutput::failure(
                "commands.camera.invalid.color",
                vec![],
            ));
        }
        // BDS scales by the reciprocal (30 → 0.11764707, not 30 / 255).
        let [red, green, blue] = rgb.map(|c| c as f32 * (1.0 / 255.0));
        Some(CameraInstructionOptionsFadeInstructionColorOption { red, green, blue })
    } else {
        None
    };
    Ok(CameraInstructionOptionsFadeInstruction { time, color })
}

/// Index of an easing in the captured `Easing` enum (the wire's ease type).
fn easing_index(ctx: &CommandContext<'_>, easing: Option<EnumValue>) -> u8 {
    let Some(easing) = easing else { return 0 };
    ctx.schema
        .syntax()
        .enum_named("Easing")
        .and_then(|e| e.values.iter().position(|v| v == &*easing))
        .unwrap_or(0) as u8
}

fn vec3(v: DVec3) -> Vec3 {
    Vec3 {
        x: v.x as f32,
        y: v.y as f32,
        z: v.z as f32,
    }
}

/// Height of an entity's collision box (players 1.8).
fn collision_height(ctx: &CommandContext<'_>, entity: ActorRef) -> f64 {
    use jolyne::valentine::actor_data_i_ds as ids;
    use jolyne::valentine::types::DataItemEntryPayload;
    if ctx.get::<Player>(entity).is_some() {
        return 1.8;
    }
    ctx.get::<crate::entity::definition::metadata::EntityMetadata>(entity)
        .and_then(|metadata| match metadata.get(ids::RESERVED_054)? {
            DataItemEntryPayload::DataItemFloatPayload(height) => Some(f64::from(height.value)),
            _ => None,
        })
        .unwrap_or_default()
}

fn unique_id(ctx: &CommandContext<'_>, entity: ActorRef) -> i64 {
    super::visuals::runtime_id(ctx.world, entity).unwrap_or(-1)
}

fn scheme_packet(scheme: EnumsControlSchemeScheme) -> ClientboundControlSchemeSetPacket {
    ClientboundControlSchemeSetPacket {
        control_scheme: scheme,
    }
}

arg_enum! {
    /// Captured `controlscheme`.
    pub enum ControlScheme in "controlscheme" {
        CameraRelativeStrafe = "camera_relative_strafe",
        CameraRelative = "camera_relative",
        PlayerRelativeStrafe = "player_relative_strafe",
        PlayerRelative = "player_relative",
        LockedPlayerRelativeStrafe = "locked_player_relative_strafe",
    }
}

overloads! {
    pub enum ControlSchemeArgs for "controlscheme" {
        0 => Set { players: Target, set: EnumValue, scheme: ControlScheme = "control scheme" },
        1 => Clear { players: Target, clear: EnumValue },
    }
}

pub fn run_controlscheme(ctx: &mut CommandContext<'_>, args: ControlSchemeArgs) -> CommandResult {
    let (target, scheme) = match args {
        ControlSchemeArgs::Set {
            players, scheme, ..
        } => (players, Some(scheme)),
        ControlSchemeArgs::Clear { players, .. } => (players, None),
    };
    let players = ctx.players(Some(&target))?;
    let cameras = Cameras::of(ctx.world);
    let allowed = |camera: CameraState| match scheme {
        Some(_) => matches!(
            root(&cameras, &camera),
            Some(FREE | FIXED_BOOM | FOLLOW_ORBIT)
        ),
        None => camera.control_scheme,
    };
    if !players.iter().all(|&p| allowed(state(ctx, p))) {
        return failure!("commands.controlscheme.failed", ctx.names(&players));
    }
    let wire = match scheme {
        None | Some(ControlScheme::LockedPlayerRelativeStrafe) => {
            EnumsControlSchemeScheme::LockedPlayerRelativeStrafe
        }
        Some(ControlScheme::CameraRelative) => EnumsControlSchemeScheme::CameraRelative,
        Some(ControlScheme::CameraRelativeStrafe) => EnumsControlSchemeScheme::CameraRelativeStrafe,
        Some(ControlScheme::PlayerRelative) => EnumsControlSchemeScheme::PlayerRelative,
        Some(ControlScheme::PlayerRelativeStrafe) => EnumsControlSchemeScheme::PlayerRelativeStrafe,
    };
    for &player in &players {
        ctx.send(player, scheme_packet(wire));
        let mut camera = state(ctx, player);
        camera.control_scheme = true;
        set_state(ctx, player, camera);
    }
    success!("commands.controlscheme.success", ctx.names(&players))
}

arg_enum! {
    /// Captured `AimAssistTargetMode`.
    pub enum AimAssistTargetMode in "AimAssistTargetMode" {
        Distance = "distance",
        Angle = "angle",
    }
}

overloads! {
    pub enum AimAssistArgs for "aimassist" {
        0 => Set {
            players: Target,
            set: EnumValue,
            x_angle: Option<f32> = "x angle",
            y_angle: Option<f32> = "y angle",
            distance: Option<f32> = "max distance",
            mode: Option<AimAssistTargetMode> = "target mode",
            preset: Option<Text> = "preset id",
        },
        1 => Clear { players: Target, clear: EnumValue },
    }
}

pub fn run_aimassist(ctx: &mut CommandContext<'_>, args: AimAssistArgs) -> CommandResult {
    match args {
        AimAssistArgs::Clear { players, .. } => {
            let players = ctx.players(Some(&players))?;
            for &player in &players {
                // Sent whether or not there was any (BDS 1.26.51).
                ctx.send(player, aim_cleared());
                let mut camera = state(ctx, player);
                camera.aim.set = None;
                camera.aim.preset = None;
                camera.aim.told = None;
                set_state(ctx, player, camera);
            }
            success!("commands.aimassist.success", ctx.names(&players))
        }
        AimAssistArgs::Set {
            players,
            x_angle,
            y_angle,
            distance,
            mode,
            preset,
            ..
        } => {
            let players = ctx.players(Some(&players))?;
            let cameras = Cameras::of(ctx.world);
            let mut settings = AimSettings::default();
            if let Some(preset) = preset {
                let Some(known) = cameras.aim_preset(&preset) else {
                    return failure!("commands.aimassist.error.unknownPreset", &*preset);
                };
                settings.preset = known.into();
            }
            if x_angle.is_some_and(|x| !(10.0..=90.0).contains(&x)) {
                return failure!("commands.aimassist.invalidxangle");
            }
            if y_angle.is_some_and(|y| !(10.0..=90.0).contains(&y)) {
                return failure!("commands.aimassist.invalidyangle");
            }
            if distance.is_some_and(|d| !(1.0..=16.0).contains(&d)) {
                return failure!("commands.aimassist.invaliddistance");
            }
            settings.angle = [
                x_angle.unwrap_or(settings.angle[0]),
                y_angle.unwrap_or(settings.angle[1]),
            ];
            settings.distance = distance.unwrap_or(settings.distance);
            settings.by_distance = mode == Some(AimAssistTargetMode::Distance);
            let able: Vec<ActorRef> = players
                .into_iter()
                .filter(|&player| state(ctx, player).aim.allowed)
                .collect();
            if able.is_empty() {
                return success!("commands.aimassist.unsupportedCameraType");
            }
            for &player in &able {
                let mut camera = state(ctx, player);
                camera.aim.set = Some(settings.clone());
                if let Some(news) = camera.aim.news(&cameras) {
                    ctx.send(player, news);
                }
                set_state(ctx, player, camera);
            }
            success!("commands.aimassist.success", ctx.names(&able))
        }
    }
}

/// Replays of the committed BDS 1.26.51 command capture
/// (`crates/bds-extractor/captures/1.26.51/operator-commands`).
#[cfg(test)]
mod bds_capture {
    use super::*;
    use crate::command::exec::evidence::{Replay, assert_same_packets, decode_current};
    use jolyne::valentine::McpePacketData;

    /// Lines naming the segment's cow, whose unique id differs between servers.
    const COW_LINES: [&str; 3] = [
        "/camera @s target_entity @e[type=cow,r=16,c=1]",
        "/camera @s target_entity @e[type=cow,r=16,c=1] target_center_offset 0 1 0",
        "/camera @s attach_to_entity @e[type=cow,r=16,c=1]",
    ];

    #[test]
    fn camera_aimassist_and_controlscheme_match_the_bds_capture() {
        let steps = Replay::new().assert_segment("camera", &[]);
        assert_same_packets(
            &steps,
            &[
                "CameraInstructionPacket",
                "CameraAimAssistPacket",
                "ClientboundControlSchemeSetPacket",
            ],
            &COW_LINES,
        );
        // The cow lines carry the same instruction for unastar's cow.
        for step in steps
            .iter()
            .filter(|s| COW_LINES.contains(&s.captured.command.as_str()))
        {
            let ids = |packets: Vec<&McpePacketData>| -> Vec<CameraInstruction> {
                packets
                    .into_iter()
                    .filter_map(|p| match p {
                        McpePacketData::CameraInstructionPacket(p) => {
                            let mut instruction = p.camera_instruction.clone();
                            if let Some(target) = &mut instruction.target {
                                target.target_actor_id = 0;
                            }
                            if let Some(attach) = &mut instruction.attach_to_entity {
                                attach.entity_actor_id = 0;
                            }
                            Some(instruction)
                        }
                        _ => None,
                    })
                    .collect()
            };
            assert_eq!(
                ids(step.sent_named("CameraInstructionPacket")),
                ids(step.captured.named("CameraInstructionPacket")),
                "{}",
                step.captured.command
            );
        }
    }

    /// The join's presets, whose order numbers those of `/camera set`, and its
    /// splines, of which vanilla has none.
    #[test]
    fn join_presets_match_the_bds_join() {
        let cameras = crate::registry::cameras::CameraDocuments::default()
            .compile_over(
                &mut Vec::new(),
                crate::server::game::join_data::tests::camera_fixture(),
            )
            .unwrap();
        let (presets, _, splines) = cameras.join_packets();
        assert_eq!(
            decode_current(include_bytes!(
                "../../../../bds-extractor/captures/1.26.71/member/join/00044-CameraPresetsPacket.bin"
            )),
            McpePacketData::CameraPresetsPacket(presets.clone())
        );
        assert_eq!(
            decode_current(include_bytes!(
                "../../../../bds-extractor/captures/1.26.71/member/join/00046-CameraSplinePacket.bin"
            )),
            McpePacketData::CameraSplinePacket(splines.clone())
        );
    }
}

#[cfg(test)]
mod tests;
