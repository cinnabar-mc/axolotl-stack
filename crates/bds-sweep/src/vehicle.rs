//! The vehicle the client sits in, and the position it reports for it.
//!
//! A client that steers a boat or a horse moves it by itself: its inputs name the vehicle
//! (`IsInClientPredictedVehicle`) and their position is the vehicle's. This client has no simulation of
//! one. A `ride` order says what it reports instead, so that BDS's own copy, how far it lets a report go
//! and how it corrects one can be read from the answers:
//!
//! * `ride server DX DY DZ`: where the server last said the vehicle is, this many thousandths off;
//! * `ride step DX DY DZ`: every input this many thousandths further than the last;
//! * `ride model GAIN KEEP HEADING`: a glide along HEADING (degrees): the speed keeps KEEP thousandths of
//!   itself and gains GAIN thousandths of a block an input while forward is held, at the server's height;
//! * `ride hold`: the last position again and again;
//! * `ride yaw YAW TURN`: the vehicle's rotation now, and its turn an input, in thousandths of a degree;
//! * `ride silent` / `ride names`: leave the vehicle out of the inputs, or name it (as from the start).

use std::collections::HashMap;

use jolyne::valentine::{ActorLink, EnumsActorLinkType};

/// What the client reports as its vehicle's position.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Report {
    Server([f32; 3]),
    Step([f32; 3]),
    Model { gain: f32, keep: f32, heading: f32 },
    Hold,
}

/// A `ride` order.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum RideOrder {
    Report(Report),
    Yaw { yaw: f32, turn: f32 },
    Names(bool),
}

impl RideOrder {
    pub(crate) fn parse<'a>(mut words: impl Iterator<Item = &'a str>) -> Option<Self> {
        let kind = words.next()?;
        let kind = kind.trim_end_matches(|c: char| !c.is_ascii_alphabetic());
        let mut thousandths = |n: usize| -> Option<Vec<f32>> {
            super::numbers(words.by_ref(), n)
                .map(|values| values.into_iter().map(|v| v as f32 / 1000.0).collect())
        };
        Some(match kind {
            "server" => Self::Report(Report::Server(thousandths(3)?.try_into().ok()?)),
            "step" => Self::Report(Report::Step(thousandths(3)?.try_into().ok()?)),
            "model" => {
                let values = thousandths(3)?;
                Self::Report(Report::Model {
                    gain: values[0],
                    keep: values[1],
                    heading: values[2] * 1000.0,
                })
            }
            "hold" => Self::Report(Report::Hold),
            "yaw" => {
                let values = thousandths(2)?;
                Self::Yaw {
                    yaw: values[0],
                    turn: values[1],
                }
            }
            "silent" => Self::Names(false),
            "names" => Self::Names(true),
            _ => return None,
        })
    }
}

/// What an input says about the vehicle.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Claim {
    pub(crate) vehicle: i64,
    pub(crate) position: [f32; 3],
    pub(crate) moved: [f32; 3],
    pub(crate) yaw: f32,
}

/// The actors the client knows, and the seat it has on one of them.
#[derive(Debug)]
pub(crate) struct Riding {
    /// The client's own actor id.
    pub(crate) own: i64,
    /// Runtime ids by actor id, and where the server last put each.
    runtime: HashMap<i64, u64>,
    places: HashMap<u64, [f32; 3]>,
    mount: Option<i64>,
    reported: [f32; 3],
    velocity: [f32; 2],
    report: Report,
    yaw: f32,
    turn: f32,
    names: bool,
}

impl Riding {
    pub(crate) fn new(own: i64) -> Self {
        Self {
            own,
            runtime: HashMap::new(),
            places: HashMap::new(),
            mount: None,
            reported: [0.0; 3],
            velocity: [0.0; 2],
            report: Report::Server([0.0; 3]),
            yaw: 0.0,
            turn: 0.0,
            names: true,
        }
    }

    pub(crate) fn order(&mut self, order: RideOrder) {
        match order {
            RideOrder::Report(report) => self.report = report,
            RideOrder::Yaw { yaw, turn } => (self.yaw, self.turn) = (yaw, turn),
            RideOrder::Names(names) => self.names = names,
        }
    }

    pub(crate) fn added(&mut self, unique: i64, runtime: u64, place: [f32; 3]) {
        self.runtime.insert(unique, runtime);
        self.places.insert(runtime, place);
    }

    /// The axes of a move the server sent; the others stay.
    pub(crate) fn moved(&mut self, runtime: u64, axes: [Option<f32>; 3]) {
        if let Some(place) = self.places.get_mut(&runtime) {
            for (at, new) in place.iter_mut().zip(axes) {
                *at = new.unwrap_or(*at);
            }
        }
    }

    /// Gets on or off by a link that names this client; whether anything changed.
    pub(crate) fn link(&mut self, link: &ActorLink) -> bool {
        if link.target_b.actor_unique_id != self.own {
            return false;
        }
        let mount =
            (link.type_ != EnumsActorLinkType::None).then_some(link.target_a.actor_unique_id);
        let changed = mount != self.mount;
        self.mount = mount;
        if changed {
            self.velocity = [0.0; 2];
            self.reported = self.place().unwrap_or(self.reported);
        }
        changed
    }

    pub(crate) fn seated(&self) -> bool {
        self.mount.is_some()
    }

    fn place(&self) -> Option<[f32; 3]> {
        self.places.get(self.runtime.get(&self.mount?)?).copied()
    }

    /// The server put the vehicle there (`CorrectPlayerMovePrediction`).
    pub(crate) fn corrected(&mut self, place: [f32; 3]) {
        if let Some(runtime) = self.mount.and_then(|mount| self.runtime.get(&mount)) {
            self.places.insert(*runtime, place);
        }
    }

    /// What the next input says, if the client sits in a vehicle and names it.
    pub(crate) fn next(&mut self, forward: bool) -> Option<Claim> {
        let vehicle = self.mount?;
        let before = self.reported;
        let server = self.place().unwrap_or(before);
        self.reported = match self.report {
            Report::Server(off) => std::array::from_fn(|i| server[i] + off[i]),
            Report::Step(step) => std::array::from_fn(|i| before[i] + step[i]),
            Report::Hold => before,
            Report::Model {
                gain,
                keep,
                heading,
            } => {
                let (sin, cos) = heading.to_radians().sin_cos();
                let push = if forward { gain } else { 0.0 };
                self.velocity = [
                    self.velocity[0] * keep - sin * push,
                    self.velocity[1] * keep + cos * push,
                ];
                [
                    before[0] + self.velocity[0],
                    server[1],
                    before[2] + self.velocity[1],
                ]
            }
        };
        self.yaw += self.turn;
        self.names.then(|| Claim {
            vehicle,
            position: self.reported,
            moved: std::array::from_fn(|i| self.reported[i] - before[i]),
            yaw: self.yaw,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jolyne::valentine::ActorUniqueId;

    fn link(vehicle: i64, rider: i64, type_: EnumsActorLinkType) -> ActorLink {
        let id = |actor_unique_id| ActorUniqueId { actor_unique_id };
        ActorLink {
            target_a: id(vehicle),
            target_b: id(rider),
            type_,
            ..Default::default()
        }
    }

    fn order(text: &str) -> Option<RideOrder> {
        RideOrder::parse(text.split_whitespace())
    }

    #[test]
    fn only_a_link_of_its_own_seats_the_client() {
        let mut riding = Riding::new(-7);
        riding.added(-3, 12, [1.0, 2.0, 3.0]);
        assert!(!riding.link(&link(-3, -8, EnumsActorLinkType::Riding)));
        assert_eq!(riding.next(false), None);
        assert!(riding.link(&link(-3, -7, EnumsActorLinkType::Riding)));
        let claim = riding.next(false).unwrap();
        assert_eq!((claim.vehicle, claim.position), (-3, [1.0, 2.0, 3.0]));
        assert!(riding.link(&link(-3, -7, EnumsActorLinkType::None)));
        assert!(!riding.seated());
    }

    #[test]
    fn a_report_follows_its_order() {
        let mut riding = Riding::new(-7);
        riding.added(-3, 12, [0.0, 5.0, 0.0]);
        riding.link(&link(-3, -7, EnumsActorLinkType::Riding));
        riding.order(order("server 500 0 -2000 ;").unwrap());
        assert_eq!(riding.next(false).unwrap().position, [0.5, 5.0, -2.0]);
        riding.moved(12, [Some(1.0), None, None]);
        assert_eq!(riding.next(false).unwrap().position, [1.5, 5.0, -2.0]);
        riding.order(order("step 0 0 250 ;").unwrap());
        assert_eq!(riding.next(false).unwrap().moved, [0.0, 0.0, 0.25]);
        riding.order(order("hold ;").unwrap());
        assert_eq!(riding.next(false).unwrap().position, [1.5, 5.0, -1.75]);
        riding.order(order("silent").unwrap());
        assert_eq!(riding.next(false), None);
        assert_eq!(order("sideways 1"), None);
    }

    #[test]
    fn a_modelled_boat_gains_and_keeps_speed_only_while_paddled() {
        let mut riding = Riding::new(-7);
        riding.added(-3, 12, [0.0; 3]);
        riding.link(&link(-3, -7, EnumsActorLinkType::Riding));
        // South, z rising.
        riding.order(order("model 40 900 0 ;").unwrap());
        let speeds: Vec<f32> = [true, true, false]
            .into_iter()
            .map(|forward| riding.next(forward).unwrap().moved[2])
            .collect();
        for (speed, expected) in speeds.into_iter().zip([0.04, 0.076, 0.0684]) {
            assert!((speed - expected).abs() < 1e-6, "{speed} {expected}");
        }
    }
}
