//! Scheduled functions in the world's level data: one record of ours,
//! `unastar_schedule`. BDS keeps a record for its own (`schedulerWT`, seen in
//! its world's database), whose layout with a function in it was never
//! recorded: that one is left alone.
//!
//! `Delayed` and `OnArea` are lists of compounds: the `Function`, the server
//! tick it is `Due`, or the `Dimension` and the `Box`, `Circle` or `TickingArea`
//! it waits for, and the source it runs as. Only what the console, a command
//! block or another stored command scheduled is saved. A function runs with the
//! rights its player has when it is due (decision 0112), and nobody is online
//! after a restart.

use std::collections::BTreeMap;

use glam::DVec3;
use unastar_data::commands::CommandPermission;

use super::{AwaitedArea, Delayed, FunctionSchedule, OnArea, Shape};
use crate::command::CommandSource;
use crate::command::context::SourceKind;
use crate::dimension::Dimension;
use crate::storage::level::nbt::{Compound, CompoundExt, Tag, read_record, write_record};

/// The longest text NBT takes.
const LONGEST: usize = u16::MAX as usize;

fn text(value: &str) -> Option<Tag> {
    (value.len() <= LONGEST).then(|| Tag::String(value.to_owned()))
}

/// Adds `source` to `fields`; `None` when it is not one that is saved.
fn put_source(fields: &mut Compound, source: &CommandSource) -> Option<()> {
    let console = match source.permission {
        CommandPermission::Owner => 1,
        CommandPermission::GameDirectors => 0,
        _ => return None,
    };
    if source.authority.is_some() {
        return None;
    }
    // As once its actor is gone (`CommandSource::resumed`).
    let nobody;
    let source = if source.actor().is_some() {
        nobody = CommandSource::server();
        &nobody
    } else {
        source
    };
    let DVec3 { x, y, z } = source.position;
    let block = i8::from(source.kind == SourceKind::CommandBlock);
    fields.extend(
        [
            ("Console", Tag::Byte(console)),
            ("CommandBlock", Tag::Byte(block)),
            ("Name", text(&source.name)?),
            ("Pos", Tag::list([x, y, z].map(Tag::Double).to_vec())),
            ("Yaw", Tag::Float(source.yaw)),
            ("Pitch", Tag::Float(source.pitch)),
            ("Anchor", Tag::Float(source.anchor as f32)),
            ("SourceDimension", Tag::Int(source.dimension.wire())),
        ]
        .map(|(name, tag)| (name.to_owned(), tag)),
    );
    Some(())
}

fn source(fields: &Compound) -> Option<CommandSource> {
    let &[Tag::Double(x), Tag::Double(y), Tag::Double(z)] = fields.list("Pos").ok()? else {
        return None;
    };
    let position = DVec3::new(x, y, z);
    let (yaw, pitch) = (fields.float("Yaw").ok()?, fields.float("Pitch").ok()?);
    let anchor = f64::from(fields.float("Anchor").ok()?);
    let finite = position.is_finite() && yaw.is_finite() && pitch.is_finite();
    (finite && anchor.is_finite()).then_some(())?;
    Some(CommandSource {
        kind: match fields.byte("CommandBlock").ok()? {
            0 => SourceKind::Server,
            1 => SourceKind::CommandBlock,
            _ => return None,
        },
        permission: match fields.byte("Console").ok()? {
            0 => CommandPermission::GameDirectors,
            1 => CommandPermission::Owner,
            _ => return None,
        },
        authority: None,
        position,
        yaw,
        pitch,
        name: fields.string("Name").ok()?.to_owned(),
        anchor,
        dimension: Dimension::try_from(fields.int("SourceDimension").ok()?).ok()?,
        depth: 0,
    })
}

fn put_delayed(queued: &Delayed) -> Option<Tag> {
    let mut fields = Compound::new();
    fields.insert("Function".into(), text(&queued.function)?);
    fields.insert("Due".into(), Tag::Long(i64::try_from(queued.due).ok()?));
    put_source(&mut fields, &queued.source)?;
    Some(Tag::Compound(fields))
}

fn delayed(tag: &Tag) -> Option<Delayed> {
    let fields = tag.as_compound()?;
    Some(Delayed {
        function: fields.string("Function").ok()?.to_owned(),
        due: u64::try_from(fields.long("Due").ok()?).ok()?,
        source: source(fields)?,
    })
}

fn put_on_area(queued: &OnArea) -> Option<Tag> {
    let mut fields = Compound::new();
    fields.insert("Function".into(), text(&queued.function)?);
    fields.insert("Dimension".into(), Tag::Int(queued.dimension.wire()));
    let (name, area) = match &queued.area {
        AwaitedArea::Chunks(Shape::Box { min, max }) => {
            ("Box", Tag::IntArray(vec![min.0, min.1, max.0, max.1]))
        }
        AwaitedArea::Chunks(Shape::Circle { center, radius }) => {
            ("Circle", Tag::IntArray(vec![center.0, center.1, *radius]))
        }
        AwaitedArea::TickingArea(name) => ("TickingArea", text(name)?),
    };
    fields.insert(name.into(), area);
    put_source(&mut fields, &queued.source)?;
    Some(Tag::Compound(fields))
}

fn on_area(tag: &Tag) -> Option<OnArea> {
    let fields = tag.as_compound()?;
    let area = match (
        fields.get("Box"),
        fields.get("Circle"),
        fields.get("TickingArea"),
    ) {
        (Some(Tag::IntArray(corners)), None, None) => {
            let &[x0, z0, x1, z1] = corners.as_slice() else {
                return None;
            };
            (x0 <= x1 && z0 <= z1).then_some(())?;
            AwaitedArea::Chunks(Shape::Box {
                min: (x0, z0),
                max: (x1, z1),
            })
        }
        (None, Some(Tag::IntArray(circle)), None) => {
            let &[x, z, radius] = circle.as_slice() else {
                return None;
            };
            (radius >= 0).then_some(())?;
            AwaitedArea::Chunks(Shape::Circle {
                center: (x, z),
                radius,
            })
        }
        (None, None, Some(Tag::String(name))) => AwaitedArea::TickingArea(name.clone()),
        _ => return None,
    };
    Some(OnArea {
        function: fields.string("Function").ok()?.to_owned(),
        area,
        dimension: Dimension::try_from(fields.int("Dimension").ok()?).ok()?,
        source: source(fields)?,
    })
}

impl FunctionSchedule {
    /// The record of what is scheduled; `None` when nothing is that is saved.
    pub(crate) fn to_record(&self) -> Option<Vec<u8>> {
        let delayed: Vec<Tag> = self.delayed.iter().filter_map(put_delayed).collect();
        let on_area: Vec<Tag> = self.on_area.iter().filter_map(put_on_area).collect();
        (!delayed.is_empty() || !on_area.is_empty()).then(|| {
            write_record(&BTreeMap::from([
                ("Delayed".to_owned(), Tag::list(delayed)),
                ("OnArea".to_owned(), Tag::list(on_area)),
            ]))
        })
    }

    /// How many functions wait for their tick, and for their area.
    #[cfg(test)]
    pub(crate) fn waiting(&self) -> (usize, usize) {
        (self.delayed.len(), self.on_area.len())
    }

    /// What a record has scheduled; `None` when any of it is unreadable.
    pub(crate) fn from_record(record: &[u8]) -> Option<Self> {
        let root = read_record(record).ok()?;
        let list = |name| root.list(name).ok();
        Some(Self {
            delayed: list("Delayed")?
                .iter()
                .map(delayed)
                .collect::<Option<_>>()?,
            on_area: list("OnArea")?.iter().map(on_area).collect::<Option<_>>()?,
        })
    }
}
