//! Forms from the plugin's request to the answer it hears, over the packets.

use crate::network::outbound;
use jolyne::valentine::McpePacketData;
use jolyne::valentine::types::EnumsModalFormCancelReason;
use serde_json::json;

use super::*;
use crate::ecs::events::PluginAction;
use crate::server::game::{GameServer, queue_actions};

struct Shown {
    world: World,
    player: Entity,
    rx: outbound::Receiver,
}

fn player() -> Shown {
    let mut world = World::new();
    world.insert_resource(EventBuffer::default());
    world.insert_resource(crate::ecs::events::ActionQueue::default());
    let (tx, rx) = outbound::channel(64);
    let session = PlayerSession::new(1, "p".into(), None, None, tx);
    let player = world.spawn(session).id();
    Shown { world, player, rx }
}

impl Shown {
    /// What a plugin's `show-form` queues, once its call returned.
    fn show(&mut self, form: &Value) -> u32 {
        let form_id = self.world.get_resource_or_init::<FormIds>().allocate();
        let action = PluginAction::ShowForm {
            entity: self.player,
            plugin_id: PluginId("owner".into()),
            form_id,
            form: form.to_string().parse().unwrap(),
        };
        queue_actions(&mut self.world, vec![action]);
        form_id
    }

    fn answer(&mut self, form_id: u32, answer: Option<&str>) {
        let response = ModalFormResponsePacket {
            form_id,
            json_response: answer.map(Into::into),
            form_cancel_reason: answer
                .is_none()
                .then_some(EnumsModalFormCancelReason::UserClosed),
        };
        GameServer::route_owned_packet(&mut self.world, self.player, 1, response.into());
    }

    /// The ids and answers the plugin hears.
    fn heard(&mut self) -> Vec<(u32, Answer)> {
        self.world
            .resource_mut::<EventBuffer>()
            .drain()
            .into_iter()
            .map(|event| match event {
                ServerEvent::FormResponse {
                    entity,
                    plugin_id,
                    form_id,
                    answer,
                } => {
                    assert_eq!((entity, &*plugin_id.0), (self.player, "owner"));
                    (form_id, answer)
                }
                other => panic!("{other:?}"),
            })
            .collect()
    }
}

fn buttons(count: usize) -> Value {
    json!({ "type": "form", "title": "Warps", "content": "Where to?",
            "buttons": vec![json!({ "text": "there" }); count] })
}

#[test]
fn an_answer_counts_once_and_only_for_an_open_form() {
    let mut shown = player();
    let form = buttons(2);
    let id = shown.show(&form);
    match shown.rx.try_recv().unwrap().data {
        McpePacketData::ModalFormRequestPacket(request) => {
            assert_eq!(request.form_id, id);
            let sent: Value = serde_json::from_slice(request.form_uijson.as_bytes()).unwrap();
            assert_eq!(sent, form);
        }
        other => panic!("{other:?}"),
    }
    shown.answer(id + 1, Some("0"));
    assert!(shown.heard().is_empty());
    // Clients end their JSON with a line break.
    shown.answer(id, Some("1\n"));
    shown.answer(id, Some("0"));
    assert_eq!(shown.heard(), [(id, Answer::Given("1".into()))]);
}

/// What does not answer the form is a closed form to the plugin.
#[test]
fn answers_the_form_does_not_offer_never_reach_the_plugin() {
    let modal =
        json!({ "type": "modal", "title": "", "content": "", "button1": "", "button2": "" });
    let settings = json!({ "type": "custom_form", "title": "", "content": [
        { "type": "label", "text": "" },
        { "type": "input", "text": "" },
        { "type": "toggle", "text": "" },
        { "type": "slider", "text": "", "min": 1, "max": 5 },
        { "type": "dropdown", "text": "", "options": ["a", "b"] },
        { "type": "step_slider", "text": "", "steps": ["a"] },
    ] });
    let long = format!(r#"[null,"{}",true,1,0,0]"#, "x".repeat(MAX_TEXT_CHARS + 1));
    let nested = "[".repeat(10_000);
    let cases: &[(&Value, &str, bool)] = &[
        (&buttons(2), "1", true),
        (&buttons(2), "2", false),
        (&buttons(2), "-1", false),
        (&buttons(2), "0.5", false),
        (&buttons(2), "\"0\"", false),
        (&buttons(0), "0", false),
        (&modal, "true", true),
        (&modal, "0", false),
        (&settings, r#"[null,"hi",true,2.5,1,0]"#, true),
        (&settings, r#"[null,"hi",true,6,1,0]"#, false),
        (&settings, r#"[null,"hi",true,2,2,0]"#, false),
        (&settings, r#"[null,"hi",true,2,1,1]"#, false),
        (&settings, r#"[null,7,true,2,1,0]"#, false),
        (&settings, r#"[null,"hi",true,2,1]"#, false),
        (&settings, &long, false),
        (&settings, &nested, false),
        (&settings, "", false),
    ];
    let mut shown = player();
    for (form, answer, passes) in cases {
        let id = shown.show(form);
        shown.answer(id, Some(answer));
        let heard = shown.heard();
        assert_eq!(heard.len(), 1, "{answer:.40}");
        assert_eq!(
            matches!(heard[0].1, Answer::Given(_)),
            *passes,
            "{answer:.40}"
        );
    }
    let id = shown.show(&modal);
    shown.answer(id, None);
    assert_eq!(shown.heard(), [(id, Answer::Closed)]);
}

/// A client that shows another screen says so: the plugin can show the form
/// again. An answer beside that claim counts for itself.
#[test]
fn a_busy_client_is_not_a_player_who_closed_the_form() {
    let mut shown = player();
    let mut respond = |json: Option<&str>, reason| {
        let form_id = shown.show(&buttons(1));
        let response = ModalFormResponsePacket {
            form_id,
            json_response: json.map(Into::into),
            form_cancel_reason: reason,
        };
        GameServer::route_owned_packet(&mut shown.world, shown.player, 1, response.into());
        shown.heard().remove(0).1
    };
    let busy = Some(EnumsModalFormCancelReason::UserBusy);
    assert_eq!(respond(None, busy), Answer::Busy);
    assert_eq!(respond(None, None), Answer::Closed);
    let other = Some(EnumsModalFormCancelReason::Unknown(9));
    assert_eq!(respond(None, other), Answer::Closed);
    assert_eq!(respond(Some("7"), busy), Answer::Closed);
    assert_eq!(respond(Some("0"), busy), Answer::Given("0".into()));
}

/// A client that never answers holds no more than [`MAX_OPEN`] forms, and one
/// whose queue is full is not waited for.
#[test]
fn unanswered_forms_are_bounded_and_close_together() {
    let mut shown = player();
    let ids: Vec<u32> = (0..=MAX_OPEN).map(|_| shown.show(&buttons(1))).collect();
    assert_eq!(shown.heard(), [(ids[0], Answer::Closed)]);
    while shown.rx.try_recv().is_ok() {}

    let close = PluginAction::CloseForms {
        entity: shown.player,
    };
    queue_actions(&mut shown.world, vec![close.clone(), close]);
    let closed: Vec<(u32, Answer)> = ids[1..].iter().map(|&id| (id, Answer::Closed)).collect();
    assert_eq!(shown.heard(), closed);
    let sent: Vec<McpePacket> = std::iter::from_fn(|| shown.rx.try_recv().ok()).collect();
    assert_eq!(sent.len(), 1, "nothing is open the second time");
    assert!(matches!(
        sent[0].data,
        McpePacketData::ClientboundCloseFormPacket(_)
    ));

    drop(std::mem::replace(&mut shown.rx, outbound::channel(1).1));
    let id = shown.show(&buttons(1));
    assert_eq!(shown.heard(), [(id, Answer::Closed)]);
}

#[test]
fn a_form_no_client_could_answer_is_refused() {
    let long = buttons(MAX_FORM_BYTES / 8).to_string();
    for form in [
        "",
        "[]",
        r#"{"type":"form","title":"no buttons"}"#,
        r#"{"type":"book","title":"","content":[]}"#,
        r#"{"type":"custom_form","title":"","content":[{"type":"slider"}]}"#,
        long.as_str(),
    ] {
        assert!(form.parse::<Form>().is_err(), "{form:.60}");
    }
}
