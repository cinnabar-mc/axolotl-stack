//! Bone meal on what grows by nothing else, and the bee nests of trees beside
//! flowers.

use super::*;

const ABOVE: IVec3 = IVec3::new(8, 2, 8);

/// Bone meal once; whether it was used.
fn feed_once(field: &mut Field, pos: IVec3) -> bool {
    let state = field.block_at(pos).unwrap();
    let kind = kind(registry().get_by_runtime_id(state).unwrap()).expect("it grows");
    feed(field, pos, state, kind, &mut Mix(3)) == Some(true)
}

#[test]
fn a_big_dripleaf_grows_a_block_from_any_part() {
    let mut field = Field::new();
    let head = [("big_dripleaf_head", StateValue::Byte(1))];
    field.write(SPOT, state("big_dripleaf", &head));
    for tall in 2..=4 {
        assert!(feed_once(&mut field, SPOT));
        for up in 0..tall {
            let at = SPOT + IVec3::Y * up;
            assert_eq!(name(&field, at), "big_dripleaf");
            let is_head = StateValue::Byte(u8::from(up + 1 == tall));
            assert_eq!(value(&field, at, "big_dripleaf_head"), is_head, "{up}");
        }
    }
    put(&mut field, SPOT + IVec3::Y * 4, "stone");
    assert!(!feed_once(&mut field, SPOT));
}

#[test]
fn a_small_dripleaf_becomes_a_big_one_under_the_roof_there_is() {
    for roof in 2..=6 {
        let mut field = Field::new();
        for upper in 0..2 {
            let half = [("upper_block_bit", StateValue::Byte(upper))];
            let at = SPOT + IVec3::Y * i32::from(upper);
            field.write(at, state("small_dripleaf_block", &half));
        }
        put(&mut field, SPOT + IVec3::Y * roof, "stone");
        assert!(feed_once(&mut field, ABOVE));
        let height = find(&field, "big_dripleaf").len() as i32;
        assert!((2..=roof.min(5)).contains(&height), "{height} under {roof}");
        let top = SPOT + IVec3::Y * (height - 1);
        assert_eq!(value(&field, top, "big_dripleaf_head"), StateValue::Byte(1));
        assert!(find(&field, "small_dripleaf_block").is_empty());
    }
}

#[test]
fn hanging_moss_grows_at_its_tip() {
    let mut field = Field::new();
    let root = SPOT + IVec3::Y * 4;
    put(&mut field, root + IVec3::Y, "stone");
    field.write(
        root,
        state("pale_hanging_moss", &[("tip", StateValue::Byte(1))]),
    );
    for longer in 1..=4 {
        assert!(feed_once(&mut field, root));
        let tip = root - IVec3::Y * longer;
        assert_eq!(value(&field, tip, "tip"), StateValue::Byte(1));
        assert_eq!(value(&field, root, "tip"), StateValue::Byte(0));
    }
    assert!(!feed_once(&mut field, root), "it reached the ground");
}

#[test]
fn seagrass_grass_and_ferns_grow_tall_with_room() {
    let mut field = Field::new();
    put(&mut field, SPOT, "seagrass");
    assert!(!feed_once(&mut field, SPOT), "no water above");
    put(&mut field, ABOVE, "water");
    assert!(feed_once(&mut field, SPOT));
    let kind = |field: &Field, pos| value(field, pos, "sea_grass_type");
    assert_eq!(kind(&field, SPOT), StateValue::Str("double_bot"));
    assert_eq!(kind(&field, ABOVE), StateValue::Str("double_top"));

    for (short, tall) in [("short_grass", "tall_grass"), ("fern", "large_fern")] {
        let mut field = Field::new();
        put(&mut field, SPOT, short);
        put(&mut field, ABOVE, "stone");
        assert!(!feed_once(&mut field, SPOT));
        put(&mut field, ABOVE, "air");
        // It grows whether the bone meal is used up or not.
        feed_once(&mut field, SPOT);
        for (at, upper) in [(SPOT, 0), (ABOVE, 1)] {
            assert_eq!(name(&field, at), tall);
            assert_eq!(
                value(&field, at, "upper_block_bit"),
                StateValue::Byte(upper)
            );
        }
    }
}

#[test]
fn mangrove_leaves_grow_a_propagule() {
    let mut field = Field::new();
    put(&mut field, ABOVE, "mangrove_leaves");
    assert!(feed_once(&mut field, ABOVE));
    assert_eq!(name(&field, SPOT), "mangrove_propagule");
    assert_eq!(value(&field, SPOT, "hanging"), StateValue::Byte(1));
    assert!(!feed_once(&mut field, ABOVE), "one is there");
}

/// Lichen on the ground covers more of it, each face held by a block, and bone
/// meal is kept once there is no face left.
#[test]
fn glow_lichen_spreads_face_by_face() {
    let mut field = Field::new();
    let down = [("multi_face_direction_bits", StateValue::Int(1))];
    field.write(SPOT, state("glow_lichen", &down));
    let mut rng = Mix(11);
    let kind = kind(registry().get_by_name("minecraft:glow_lichen").unwrap()).unwrap();
    let mut used = 0;
    for _ in 0..20 {
        let state = field.block_at(SPOT).unwrap();
        used += usize::from(feed(&mut field, SPOT, state, kind, &mut rng) == Some(true));
    }
    let found = find(&field, "glow_lichen");
    assert_eq!(used, 4, "the four blocks beside it on the ground");
    assert_eq!(found.len(), 5);
    for at in found {
        assert_eq!(value(&field, at, "multi_face_direction_bits"), down[0].1);
    }
}

/// Some birch grown beside a poppy has a nest under its leaves, open to the
/// south; none has without a flower.
#[cfg(feature = "java-data")]
#[test]
fn trees_beside_flowers_may_have_a_bee_nest() {
    let ready = state("birch_sapling", &[("age_bit", StateValue::Byte(1))]);
    let nest = |flower: Option<&str>, tries: u64| {
        (0..tries).find_map(|seed| {
            let mut field = Field::new();
            field.write(SPOT, ready);
            if let Some(flower) = flower {
                put(&mut field, SPOT + IVec3::new(2, 0, 1), flower);
            }
            let mut rng = Mix(1000 + seed);
            for _ in 0..200 {
                let state = field.block_at(SPOT).unwrap();
                if state != ready {
                    break;
                }
                let kind = kind(registry().get_by_runtime_id(state).unwrap()).unwrap();
                feed(&mut field, SPOT, state, kind, &mut rng);
            }
            let at = find(&field, "bee_nest").first().copied()?;
            Some((field, at))
        })
    };
    let (field, at) = nest(Some("poppy"), 400).expect("one in twenty has one");
    assert_eq!(value(&field, at, "direction"), StateValue::Int(0));
    assert_eq!(name(&field, at + IVec3::Z), "air");
    let trunk = IVec3::new(SPOT.x, at.y, SPOT.z);
    assert_eq!((at - trunk).abs().element_sum(), 1);
    assert_eq!(name(&field, trunk), "birch_log");
    assert!(nest(None, 60).is_none());
}
