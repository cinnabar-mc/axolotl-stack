#![cfg(feature = "bedrock_1_26_70")]

use bytes::{BufMut, BytesMut};
use valentine::bedrock::codec::BedrockCodec;
use valentine::bedrock::error::DecodeError;
use valentine::bedrock::version::v1_26_70::*;

#[test]
fn owned_and_borrowed_arrays_reject_impossible_lengths() {
    let mut wire = BytesMut::new();
    wire.put_u32_le(1); // image width
    wire.put_u32_le(1); // image height
    valentine::protocol::wire::write_var_u32(&mut wire, u32::MAX);
    wire.put_u8(42);
    let wire = wire.freeze();
    assert!(matches!(
        SkinImage::decode(&mut wire.clone(), ()),
        Err(DecodeError::ArrayLengthExceeded { .. })
    ));
    assert!(matches!(
        SkinImageView::decode(&mut wire.clone()),
        Err(DecodeError::ArrayLengthExceeded { .. })
    ));
}
