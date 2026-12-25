use super::*;
use crate::command::exec::PermissionLevel;
use crate::entity::components::GameMode;
use crate::server::game::join::own_game_mode;

fn world(house: HouseRules) -> World {
    let mut world = World::new();
    world.insert_resource(ServerConfigResource(crate::server::ServerConfig {
        house,
        default_player_permission_level: PermissionLevel::Member,
        ..Default::default()
    }));
    world
}

#[test]
fn a_joining_client_is_told() {
    let mut start = StartGamePacket::default();
    HouseRules::default().announce(&mut start);
    let settings = &start.settings;
    assert!(settings.commands_enabled);
    assert!(!settings.persona_disabled && !settings.custom_skins_disabled);
    assert!(!settings.disable_player_interactions);
    assert_eq!(
        settings.chat_restriction_level,
        EnumsChatRestrictionLevel::None
    );

    let strict = HouseRules {
        allow_cheats: false,
        chat_restriction: ChatRestriction::Disabled,
        disable_player_interaction: true,
        disable_custom_skins: true,
        disable_persona: true,
        ..Default::default()
    };
    strict.announce(&mut start);
    let settings = &start.settings;
    assert!(!settings.commands_enabled);
    assert!(settings.persona_disabled && settings.custom_skins_disabled);
    assert!(settings.disable_player_interactions);
    assert_eq!(
        settings.chat_restriction_level,
        EnumsChatRestrictionLevel::Disabled
    );
}

#[test]
fn a_forced_game_mode_replaces_the_stored_one() {
    let creative = 1;
    let free = HouseRules::default();
    assert_eq!(
        own_game_mode(free.game_mode(creative)),
        Some(GameMode::Creative)
    );
    let forced = HouseRules {
        force_gamemode: true,
        ..Default::default()
    };
    assert_eq!(own_game_mode(forced.game_mode(creative)), None);
}

#[test]
fn restricted_chat_leaves_operators_only_what_disabled_leaves_them() {
    for (restriction, member, operator) in [
        (ChatRestriction::None, false, false),
        (ChatRestriction::Dropped, true, true),
        (ChatRestriction::Disabled, true, false),
    ] {
        let mut world = world(HouseRules {
            chat_restriction: restriction,
            ..Default::default()
        });
        let anybody = world.spawn_empty().id();
        let chosen = world.spawn(Operator).id();
        assert_eq!(is_muted(&world, anybody), member, "{restriction:?}");
        assert_eq!(is_muted(&world, chosen), operator, "{restriction:?}");
    }
}

/// What `/changesetting` said counts until the server stops.
#[test]
fn a_changed_setting_overrules_the_file() {
    for file in [true, false] {
        let mut world = world(HouseRules {
            allow_cheats: file,
            ..Default::default()
        });
        assert_eq!(cheats_allowed(&world), file);
        world.insert_resource(ServerSettings {
            allow_cheats: Some(!file),
            ..Default::default()
        });
        assert_eq!(cheats_allowed(&world), !file);
    }
}
