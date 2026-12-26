#[cfg(feature = "bedrock_1_26_70")]
#[test]
fn exposes_bedrock_1_26_70_with_protocol_2259() {
    use valentine::bedrock::version::v1_26_70;
    assert_eq!(v1_26_70::GAME_VERSION, "1.26.70");
    assert_eq!(v1_26_70::PROTOCOL_VERSION, 2259);
    assert_eq!(v1_26_70::INFO.minecraft_version, "1.26.70");
    assert_eq!(v1_26_70::INFO.protocol_version, 2259);
}
