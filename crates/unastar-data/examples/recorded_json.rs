//! Prints a recorded packet (`crates/bds-extractor/captures`, header and payload) as the
//! JSON the extraction tools in `tools/` read, the form `bds-extractor` writes itself:
//!
//! ```sh
//! cargo run -p unastar-data --example recorded_json -- <packet.bin> > <packet.json>
//! ```

use bytes::Buf;
use valentine::bedrock::codec::{BedrockCodec, BedrockSized, VarUInt};
use valentine::bedrock::version::v1_26_70::{McpePacketArgs, McpePacketData};

#[path = "../../bds-extractor/src/debug_json.rs"]
#[allow(dead_code)]
mod debug_json;

fn main() -> anyhow::Result<()> {
    let path = std::env::args().nth(1).expect("the packet's file");
    let bytes = std::fs::read(path)?;
    let length = VarUInt(u32::try_from(bytes.len())?);
    let mut prefix = [0; 5];
    length
        .encode(&mut &mut prefix[..])
        .map_err(|e| anyhow::anyhow!("{e:?}"))?;
    let mut framed = (&prefix[..length.encoded_size()]).chain(&*bytes);
    let (_, packet) = McpePacketData::decode_inner(&mut framed, McpePacketArgs)
        .map_err(|e| anyhow::anyhow!("{e:?}"))?;
    anyhow::ensure!(!framed.has_remaining(), "bytes after the packet");
    let mut value = debug_json::to_json(&format!("{packet:?}"))?;
    let packet = value
        .as_object_mut()
        .and_then(|outer| outer.values_mut().next());
    println!("{}", packet.expect("a packet").take());
    Ok(())
}
