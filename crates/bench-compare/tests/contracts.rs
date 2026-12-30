use bench_compare::transport;

#[test]
fn transport_payload_matches_cross_language_contract() {
    for size in transport::SIZES {
        let payload = transport::payload(size);
        assert_eq!(payload.len(), size);
        assert_eq!(payload[0], 0xfe);
        for (index, byte) in payload.iter().enumerate().skip(1) {
            assert_eq!(*byte, (index % 251) as u8);
        }
    }
}

/// The timed decoder must read the same current-layout bytes the encoder produced.
#[test]
fn timed_codecs_use_the_validated_frames() {
    let cases = bench_compare::codec::load().unwrap();
    assert!(cases.iter().any(|case| case.name == "StartGame"));
    assert!(cases.iter().any(|case| case.name == "Spawn"));
    for case in cases {
        case.decode_owned();
        if case.borrowed_supported {
            case.decode_borrowed();
        }
        let mut encoded = bytes::BytesMut::new();
        case.encode(&mut encoded);
        assert_eq!(case.batch_entries, encoded, "{}", case.name);
        if case.frames.len() == 1 {
            let mut packet = encoded.as_ref();
            valentine::protocol::wire::read_var_u32(&mut packet).unwrap();
            assert_eq!(case.payload_bytes, packet.len(), "{}", case.name);
        } else {
            assert_eq!(case.payload_bytes, encoded.len(), "{}", case.name);
        }
    }
}

#[test]
fn stream_round_trips_upgraded_batches() {
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_bench-compare"))
        .args(["stream", "--iterations", "1"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let rows: Vec<serde_json::Value> = serde_json::Deserializer::from_slice(&output.stdout)
        .into_iter()
        .collect::<Result<_, _>>()
        .unwrap();
    let cases = bench_compare::codec::load().unwrap();
    for batch in cases.iter().filter(|case| case.frames.len() > 1) {
        let mut matches = rows.iter().filter(|row| row["name"] == batch.name);
        assert!(
            matches
                .clone()
                .any(|row| row["operation"] == "typed_deflate_encrypted")
        );
        assert!(matches.all(|row| row["payload_bytes"] == batch.batch_entries.len()));
    }
}
