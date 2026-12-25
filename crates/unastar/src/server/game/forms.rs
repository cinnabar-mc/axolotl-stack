//! Forms: screens of buttons, questions and settings a plugin shows a player.
//!
//! BDS 1.26.51 shows forms for behaviour-pack scripts only; here plugins do
//! (`show-form` of the WIT world). `ModalFormRequest` carries the form as JSON
//! and an id, `ModalFormResponse` what the player answered.
//!
//! The answer is a client's claim. It counts once, for a form this player has
//! open, and only when it answers that form: a button the form has, a number
//! inside its slider, one of its options. Anything else reaches the plugin as
//! a form that was closed, so a plugin never has to check it again.

use std::fmt;
use std::sync::Arc;

use bevy_ecs::prelude::{Component, Entity, Resource, World};
use jolyne::valentine::types::EnumsModalFormCancelReason;
use jolyne::valentine::{
    ClientboundCloseFormPacket, McpePacket, ModalFormRequestPacket, ModalFormResponsePacket,
};
use serde::Deserialize;
use serde_json::Value;

use crate::ecs::events::{EventBuffer, ServerEvent};
use crate::entity::components::PlayerSession;
use crate::plugin::manifest::PluginId;

/// The longest form a plugin may show, in bytes of JSON.
pub const MAX_FORM_BYTES: usize = 32 * 1024;
/// The longest answer that is read; a longer one closes the form.
const MAX_ANSWER_BYTES: usize = 32 * 1024;
/// The most characters of an answered text field.
const MAX_TEXT_CHARS: usize = 4096;
/// The most forms a player has open. The oldest is closed for the next one: a
/// client that never answers keeps no plugin from showing another.
const MAX_OPEN: usize = 8;

/// Why a form is not shown.
#[derive(Debug, thiserror::Error)]
pub enum FormError {
    #[error("the form is {0} bytes long, more than a player is sent")]
    TooLong(usize),
    #[error("not a form: {0}")]
    Malformed(#[from] serde_json::Error),
}

/// A form as the client reads it, as far as an answer depends on it.
#[derive(Debug, Deserialize)]
#[serde(tag = "type")]
enum Questions {
    /// A list of buttons, answered with the place of one.
    #[serde(rename = "form")]
    Buttons {
        #[serde(rename = "title")]
        _title: Value,
        buttons: Vec<Value>,
    },
    /// Two buttons, answered with whether it was the first.
    #[serde(rename = "modal")]
    Choice {
        #[serde(rename = "title")]
        _title: Value,
        #[serde(rename = "button1")]
        _yes: Value,
        #[serde(rename = "button2")]
        _no: Value,
    },
    /// A list of settings, answered with a value for each.
    #[serde(rename = "custom_form")]
    Settings {
        #[serde(rename = "title")]
        _title: Value,
        content: Vec<Setting>,
    },
}

/// One line of a form of settings.
#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Setting {
    Label,
    Header,
    Divider,
    Input,
    Toggle,
    Slider { min: f64, max: f64 },
    Dropdown { options: Vec<Value> },
    StepSlider { steps: Vec<Value> },
}

impl Setting {
    fn is_answered_by(&self, answer: &Value) -> bool {
        let one_of = |options: &[Value]| {
            answer
                .as_u64()
                .is_some_and(|chosen| chosen < options.len() as u64)
        };
        match self {
            Self::Label | Self::Header | Self::Divider => answer.is_null(),
            Self::Input => answer
                .as_str()
                .is_some_and(|text| text.chars().count() <= MAX_TEXT_CHARS),
            Self::Toggle => answer.is_boolean(),
            Self::Slider { min, max } => answer
                .as_f64()
                .is_some_and(|value| (*min..=*max).contains(&value)),
            Self::Dropdown { options } => one_of(options),
            Self::StepSlider { steps } => one_of(steps),
        }
    }
}

impl Questions {
    fn are_answered_by(&self, answer: &Value) -> bool {
        match self {
            Self::Buttons { buttons, .. } => answer
                .as_u64()
                .is_some_and(|pressed| pressed < buttons.len() as u64),
            Self::Choice { .. } => answer.is_boolean(),
            Self::Settings { content, .. } => answer.as_array().is_some_and(|answers| {
                answers.len() == content.len()
                    && content
                        .iter()
                        .zip(answers)
                        .all(|(setting, answer)| setting.is_answered_by(answer))
            }),
        }
    }
}

/// A form that can be shown.
#[derive(Clone)]
pub struct Form {
    json: Arc<str>,
    questions: Arc<Questions>,
}

impl fmt::Debug for Form {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Form({} bytes)", self.json.len())
    }
}

impl std::str::FromStr for Form {
    type Err = FormError;

    /// Reads the JSON of a form; one a client could not answer is refused.
    fn from_str(json: &str) -> Result<Self, FormError> {
        if json.len() > MAX_FORM_BYTES {
            return Err(FormError::TooLong(json.len()));
        }
        Ok(Self {
            questions: Arc::new(serde_json::from_str(json)?),
            json: json.into(),
        })
    }
}

/// The id the next form gets, or whatever else a plugin shows
/// ([`super::shown`]). Ids are the server's: two plugins never share one.
#[derive(Resource, Debug, Default)]
pub struct FormIds(u32);

impl FormIds {
    pub fn allocate(&mut self) -> u32 {
        self.0 = self.0.wrapping_add(1);
        self.0
    }

    /// Whether `id` was given to something.
    pub fn has_given(&self, id: u64) -> bool {
        (1..=u64::from(self.0)).contains(&id)
    }
}

#[derive(Debug)]
struct OpenForm {
    id: u32,
    plugin: PluginId,
    questions: Arc<Questions>,
}

/// The forms a player has not answered, oldest first.
#[derive(Component, Debug, Default)]
pub struct OpenForms(Vec<OpenForm>);

/// What became of a form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    /// The JSON of an answer the form offers.
    Given(String),
    /// The player closed it, another form or the server did, or the client
    /// sent what does not answer it.
    Closed,
    /// The client showed another screen (its chat, an inventory) and never
    /// showed the form.
    Busy,
}

/// Tells the plugin of `form` what became of it.
fn tell(world: &mut World, player: Entity, form: OpenForm, answer: Answer) {
    if let Some(mut events) = world.get_resource_mut::<EventBuffer>() {
        events.push(ServerEvent::FormResponse {
            entity: player,
            plugin_id: form.plugin,
            form_id: form.id,
            answer,
        });
    }
}

/// Shows `player` a form of `plugin`. When the client cannot be sent it, the
/// plugin hears of a closed form.
pub(crate) fn show(world: &mut World, player: Entity, plugin: PluginId, id: u32, form: &Form) {
    let Some(session) = world.get::<PlayerSession>(player) else {
        return;
    };
    let sent = session.send(McpePacket::from(ModalFormRequestPacket {
        form_id: id,
        form_uijson: (&*form.json).into(),
    }));
    let open = OpenForm {
        id,
        plugin,
        questions: form.questions.clone(),
    };
    if !sent {
        tell(world, player, open, Answer::Closed);
        return;
    }
    let oldest = {
        let mut target = world.entity_mut(player);
        let mut entry = target.entry::<OpenForms>().or_default();
        let mut forms = entry.get_mut();
        let oldest = (forms.0.len() >= MAX_OPEN).then(|| forms.0.remove(0));
        forms.0.push(open);
        oldest
    };
    if let Some(oldest) = oldest {
        tell(world, player, oldest, Answer::Closed);
    }
}

/// Closes every form `player` has open, whichever plugin showed it: the
/// packet names none.
pub(crate) fn close(world: &mut World, player: Entity) {
    let Some(forms) = world
        .get_mut::<OpenForms>(player)
        .map(|mut forms| std::mem::take(&mut forms.0))
        .filter(|forms| !forms.is_empty())
    else {
        return;
    };
    if let Some(session) = world.get::<PlayerSession>(player) {
        let _ = session.send(McpePacket::from(ClientboundCloseFormPacket {}));
    }
    for form in forms {
        tell(world, player, form, Answer::Closed);
    }
}

/// `player` answered or closed a form. A form it does not have open, or has
/// answered before, is ignored.
pub fn answered(world: &mut World, player: Entity, response: &ModalFormResponsePacket) {
    let Some(form) = world.get_mut::<OpenForms>(player).and_then(|mut forms| {
        let place = forms
            .0
            .iter()
            .position(|form| form.id == response.form_id)?;
        Some(forms.0.remove(place))
    }) else {
        return;
    };
    let busy = response.json_response.is_none()
        && response.form_cancel_reason == Some(EnumsModalFormCancelReason::Userbusy);
    let answer = response
        .json_response
        .as_ref()
        .map(|json| json.as_bytes())
        .filter(|json| json.len() <= MAX_ANSWER_BYTES)
        .and_then(|json| serde_json::from_slice::<Value>(json).ok())
        .filter(|answer| form.questions.are_answered_by(answer))
        .map(|answer| Answer::Given(answer.to_string()))
        .unwrap_or(if busy { Answer::Busy } else { Answer::Closed });
    tell(world, player, form, answer);
}

#[cfg(test)]
mod tests;
