use serde_json::{Value, json};

use super::*;

/// The villages BDS 1.26.51 saved, by session.
fn recording() -> Value {
    serde_json::from_str(include_str!(
        "../../../../../../unastar-data/data/measured/technical/village_records.json"
    ))
    .unwrap()
}

fn villages(recording: &Value) -> Vec<&Value> {
    let sessions = recording.as_object().unwrap().values();
    sessions
        .flat_map(|villages| villages.as_array().unwrap())
        .collect()
}

/// A tag as the recording has it, without its type.
fn plain(tag: &Tag) -> Value {
    match tag {
        Tag::Float(value) => json!(value),
        Tag::String(text) => json!(text),
        Tag::List(_, items) => items.iter().map(plain).collect(),
        Tag::Compound(fields) => {
            let fields = fields.iter().map(|(name, tag)| (name.clone(), plain(tag)));
            Value::Object(fields.collect())
        }
        number => json!(whole(Some(number)).expect("a whole number")),
    }
}

/// A tag of the recording with the type public descriptions give it.
fn typed(name: &str, value: &Value) -> Tag {
    match value {
        Value::String(text) => Tag::String(text.clone()),
        Value::Array(items) => Tag::list(items.iter().map(|item| typed(name, item)).collect()),
        Value::Object(fields) => Tag::Compound(
            fields
                .iter()
                .map(|(name, value)| (name.clone(), typed(name, value)))
                .collect(),
        ),
        number if name == "Radius" => Tag::Float(number.as_f64().unwrap() as f32),
        number => {
            let number = number.as_i64().unwrap();
            match name {
                "Initialized" | "Version" | "Skip" | "UseAABB" => Tag::Byte(number as i8),
                "BDTime" | "GDTime" | "MTick" | "PDTick" | "Tick" | "TS" | "ID" | "VillagerID"
                | "Capacity" | "OwnerCount" | "Weight" | "last_worked" => Tag::Long(number),
                _ => Tag::Int(number as i32),
            }
        }
    }
}

const KEY: &str = "VILLAGE_Overworld_5f7a3c1e-0000-4000-8000-000000000001";

/// The records of a recorded village under the keys of [`KEY`].
fn records(village: &Value) -> Vec<RawRecord> {
    PARTS
        .iter()
        .map(|part| {
            let Tag::Compound(record) = typed("", &village[part]) else {
                panic!("{part} is a compound");
            };
            (format!("{KEY}_{part}").into_bytes(), write_record(&record))
        })
        .collect()
}

fn overworld(records: &[RawRecord]) -> Option<SavedVillages> {
    read(records).remove(&Dimension::Overworld)
}

fn sorted(mut records: Vec<RawRecord>) -> Vec<RawRecord> {
    records.sort();
    records
}

/// The same people with the same places in a village as large are saved as BDS saved
/// them, field by field.
#[test]
fn a_village_is_saved_as_bds_saves_it() {
    let recording = recording();
    let mut trades = 0;
    for theirs in villages(&recording) {
        let mut theirs = theirs.clone();
        let known = overworld(&records(&theirs)).expect("readable");
        let theirs_saved = &known.villages[KEY];
        let mut ours = SavedVillages::default();
        let key: Arc<str> = KEY.into();
        let founded = theirs["INFO"]["BDTime"].as_i64().unwrap() - BAD_TIME;
        for list in theirs["DWELLERS"]["Dwellers"].as_array_mut().unwrap() {
            for actor in list["actors"].as_array_mut().unwrap() {
                let id = actor["ID"].as_i64().unwrap();
                let at = |i: usize| actor["last_saved_pos"][i].as_i64().unwrap() as i32;
                let claims = theirs_saved.claims(id);
                assert!(claims.bed.is_some() && claims.bell.is_none());
                // Everyone that works here is a fletcher.
                let trade = claims.job.map(|_| Trade {
                    name: "fletcher",
                    event: "minecraft:become_fletcher".into(),
                    sound: "block.fletching_table.use",
                    weight: weight_of("fletcher"),
                });
                trades += usize::from(trade.is_some());
                let look = Look {
                    role: Role::Villager,
                    feet: IVec3::new(at(0), at(1), at(2)),
                    claims,
                    trade: trade.as_ref(),
                    worked: actor["last_worked"].as_u64(),
                };
                ours.note(&key, id, &look, founded);
                ours.note(&key, id, &look, actor["TS"].as_i64().unwrap());
            }
        }
        let standings: Vec<Standing> = theirs_saved
            .standings()
            .map(|(id, value)| Standing::remembered(Who::by_id(id), value, 1))
            .collect();
        let now = theirs["INFO"]["Tick"].as_u64().unwrap();
        let bounds = theirs_saved.bounds().unwrap();
        ours.update(KEY, bounds, None, standings.iter(), now);
        let ours = &ours.villages[KEY];
        for (part, record) in PARTS.iter().zip(&ours.parts) {
            let record = plain(&Tag::Compound(record.clone()));
            assert_eq!(record, theirs[part], "{part}");
        }
    }
    assert_eq!(trades, 2);
}

/// A tag of `village_world.json`, which has their types.
fn exact(value: &Value) -> Tag {
    match value {
        Value::Array(items) => Tag::list(items.iter().map(exact).collect()),
        Value::Object(fields) => {
            let one = fields.iter().next().filter(|_| fields.len() == 1);
            let number = |value: &Value| value.as_i64().expect("a whole number");
            match one.map(|(kind, value)| (kind.as_str(), value)) {
                Some(("Byte", value)) => Tag::Byte(number(value) as i8),
                Some(("Int", value)) => Tag::Int(number(value) as i32),
                Some(("Long", value)) => Tag::Long(number(value)),
                Some(("Float", value)) => Tag::Float(value.as_f64().unwrap() as f32),
                Some(("String", value)) => Tag::String(value.as_str().unwrap().into()),
                _ => Tag::Compound(
                    fields
                        .iter()
                        .map(|(name, value)| (name.clone(), exact(value)))
                        .collect(),
                ),
            }
        }
        other => panic!("{other} has no type"),
    }
}

/// A village with nine trades, a bell and a cat that BDS 1.26.51 founded, and two of
/// ours with ten trades, a golem and a cat that it took over: the same people doing the
/// same are saved to the same tags, types and all.
#[test]
fn a_whole_village_is_saved_as_bds_saves_it() {
    let measured = |text: &str| serde_json::from_str::<Value>(text).unwrap();
    let native = measured(include_str!(
        "../../../../../../unastar-data/data/measured/technical/village_native.json"
    ));
    let taken_over = measured(include_str!(
        "../../../../../../unastar-data/data/measured/technical/village_world.json"
    ));
    let villages = |recording: &Value| recording["villages"].as_object().unwrap().clone();
    assert_eq!(saves_the_same(&villages(&native), true), (9, 10, 1));
    assert_eq!(saves_the_same(&villages(&taken_over), false), (10, 10, 2));
}

/// How many job sites, bells and golems and cats there are in `villages`, each of which
/// is saved again as it is there. The weights of job sites are ours if BDS took none
/// itself.
fn saves_the_same(
    villages: &serde_json::Map<String, Value>,
    native: bool,
) -> (usize, usize, usize) {
    let (mut sites, mut bells, mut others) = (0, 0, 0);
    for (key, theirs) in villages {
        let raw: Vec<RawRecord> = PARTS
            .iter()
            .map(|part| {
                let Tag::Compound(record) = exact(&theirs[part]) else {
                    panic!("{part} is a compound");
                };
                (format!("{key}_{part}").into_bytes(), write_record(&record))
            })
            .collect();
        let known = overworld(&raw).expect("readable");
        let theirs = &known.villages[key.as_str()];
        let mut ours = SavedVillages::default();
        let key: Arc<str> = key.as_str().into();
        for role in [Role::Villager, Role::Defender, Role::Cat] {
            for id in theirs.dwellers(role) {
                let (_, feet) = theirs.last_places().find(|(one, _)| *one == id).unwrap();
                let claims = theirs.claims(id);
                let owners = items(&theirs.parts[3], "POI").unwrap().iter();
                let mut own = owners.filter_map(Tag::as_compound);
                let own = own.find(|one| whole(one.get("VillagerID")) == Some(id));
                let site = own.and_then(|own| items(own, "instances")?[2].as_compound());
                let text = |name: &str| match site.and_then(|site| site.get(name)) {
                    Some(Tag::String(text)) => text.clone(),
                    _ => String::new(),
                };
                let trade = claims.job.map(|_| Trade {
                    name: Box::leak(text("Name").into_boxed_str()),
                    event: text("InitEvent"),
                    sound: Box::leak(text("SoundEvent").into_boxed_str()),
                    weight: if native {
                        weight_of(&text("Name"))
                    } else {
                        SITE_WEIGHT
                    },
                });
                sites += usize::from(trade.is_some());
                bells += usize::from(claims.bell.is_some());
                others += usize::from(role != Role::Villager);
                let look = Look {
                    role,
                    feet,
                    claims,
                    trade: trade.as_ref(),
                    worked: theirs.worked(id),
                };
                let lists = items(&theirs.parts[1], "Dwellers").unwrap().iter();
                let mut all = lists
                    .filter_map(|list| items(list.as_compound()?, "actors"))
                    .flatten()
                    .filter_map(Tag::as_compound);
                let own = all.find(|one| whole(one.get("ID")) == Some(id)).unwrap();
                ours.note(&key, id, &look, whole(own.get("TS")).unwrap());
            }
        }
        let standings: Vec<Standing> = theirs
            .standings()
            .map(|(id, value)| Standing::remembered(Who::by_id(id), value, 1))
            .collect();
        let now = u64::try_from(whole(theirs.parts[0].get("Tick")).unwrap()).unwrap();
        let bounds = theirs.bounds().unwrap();
        ours.update(&key, bounds, theirs.fades(), standings.iter(), now);
        let ours = &mut ours.villages.get_mut(&key).unwrap().parts;
        // Only of a village that was loaded from disk, and not known what for.
        let loaded = theirs.parts[0]["PDTick"].clone();
        ours[0].insert("PDTick".into(), loaded);
        for (part, (ours, theirs)) in PARTS.iter().zip(ours.iter().zip(&theirs.parts)) {
            assert_eq!(ours, theirs, "{part} of {key}");
        }
    }
    (sites, bells, others)
}

/// What BDS wrote stays byte for byte until something changes, and then only that
/// does, in the type it had; so does what this server does not know.
#[test]
fn a_record_of_bds_changes_only_where_the_village_did() {
    let recording = recording();
    let mut raw = records(&recording["village_players_0"][0]);
    let mut info = read_record(&raw[0].1).unwrap();
    info.insert("Unknown".into(), Tag::Short(3));
    info.insert("Tick".into(), Tag::Int(7));
    raw[0].1 = write_record(&info);
    let mut saved = overworld(&raw).expect("readable");
    assert_eq!(saved.records(), raw);

    let bounds = saved.villages[KEY].bounds().unwrap();
    let players: Vec<_> = saved.villages[KEY].standings().collect();
    let (player, value) = players[0];
    let change = [
        Standing::remembered(Who::by_id(player), value + 3, 9),
        Standing::remembered(Who::by_id(77), -4, 1),
        // Its unique id was never seen: it is in the villagers' records only.
        Standing::remembered(Uuid::from_u128(1).into(), -9, 1),
    ];
    saved.update(KEY, bounds, None, change.iter(), 40);
    let after: Vec<_> = saved.villages[KEY].standings().collect();
    assert_eq!(after[0], (player, value + 3));
    assert_eq!(after[1..players.len()], players[1..]);
    assert_eq!(after[players.len()..], [(77, -4)]);
    info.insert("Tick".into(), Tag::Int(40));
    assert_eq!(saved.villages[KEY].parts[0], info);
    assert_eq!(saved.records()[1], raw[1], "nobody moved");
    assert_eq!(saved.records()[3], raw[3], "nor gave a place up");
}

/// Who dies or moves away is struck out, and the village with its last dweller.
#[test]
fn a_record_goes_with_the_last_of_its_dwellers() {
    let recording = recording();
    let mut saved = overworld(&records(&recording["village_bounds_0"][0])).expect("readable");
    let ids: Vec<i64> = saved.villages[KEY].all_dwellers();
    assert_eq!(ids.len(), 3);
    let first = saved.villager(ids[0]).expect("it lives here");
    assert_eq!(&*first.village, KEY);
    assert!(first.claims.job.is_some());

    let other: Arc<str> = "VILLAGE_Overworld_2".into();
    let look = Look {
        role: Role::Villager,
        feet: IVec3::ZERO,
        claims: first.claims,
        trade: None,
        worked: None,
    };
    saved.note(&other, ids[0], &look, 5);
    assert_eq!(saved.villager(ids[0]).unwrap().village, other);
    assert_eq!(saved.villages[KEY].all_dwellers(), ids[1..]);
    assert_eq!(saved.villages[KEY].places().count(), 2, "a bed each");
    for id in &ids {
        saved.forget(*id);
        saved.forget(*id);
        assert!(saved.villager(*id).is_none());
    }
    assert!(saved.records().is_empty() && saved.dwellers.is_empty());
}

/// A village is read whole or not at all, and the others all the same.
#[test]
fn an_unreadable_part_takes_its_village_out_and_no_other() {
    let recording = recording();
    let raw = records(&recording["village_bounds_0"][0]);
    let other: Vec<RawRecord> = records(&recording["village_bounds_0"][1])
        .into_iter()
        .map(|(key, value)| {
            let key = String::from_utf8(key).unwrap();
            (key.replace("Overworld", "Nether").into_bytes(), value)
        })
        .collect();
    let change = |part: usize, change: &dyn Fn(&mut Compound)| {
        let mut raw = raw.clone();
        let mut record = read_record(&raw[part].1).unwrap();
        change(&mut record);
        raw[part].1 = write_record(&record);
        raw
    };
    let mut cut = raw.clone();
    cut[1].1.pop();
    let text = |name: &'static str| {
        move |c: &mut Compound| {
            c.insert(name.into(), Tag::String("7".into()));
        }
    };
    let broken = [
        cut,
        raw[..3].to_vec(),
        change(0, &text("X0")),
        change(0, &|c| {
            c.insert("X0".into(), Tag::Int(i32::MAX));
        }),
        change(1, &text("Dwellers")),
        change(1, &|c| edit(c, "Dwellers", |lists| drop(lists.pop()))),
        change(2, &|c| {
            edit(c, "Players", |players| {
                players.push(Tag::Compound(Compound::new()))
            });
        }),
        change(3, &text("POI")),
    ];
    for (case, broken) in broken.into_iter().enumerate() {
        let all: Vec<RawRecord> = broken.into_iter().chain(other.clone()).collect();
        let mut villages = read(&all);
        assert!(!villages.contains_key(&Dimension::Overworld), "{case}");
        let nether = villages.get_mut(&Dimension::Nether).unwrap();
        assert_eq!(sorted(nether.records()), sorted(other.clone()), "{case}");
    }
}

#[test]
fn a_key_names_a_dimension_a_village_and_a_part() {
    let village = "VILLAGE_TheEnd_0a-1";
    let key = format!("{village}_POI");
    assert_eq!(
        parse(key.as_bytes()),
        Some((Dimension::TheEnd, village, "POI"))
    );
    let old = "VILLAGE_0a-1";
    let key = format!("{old}_INFO");
    assert_eq!(
        parse(key.as_bytes()),
        Some((Dimension::Overworld, old, "INFO"))
    );
    for key in [
        "VILLAGE_INFO",
        "VILLAGE_Moon_0a_INFO",
        "VILLAGE__INFO",
        "VILLAGE_x y_INFO",
    ] {
        assert_eq!(parse(key.as_bytes()), None, "{key}");
    }
    assert_eq!(parse(b"VILLAGE_\xff_INFO"), None);
}
