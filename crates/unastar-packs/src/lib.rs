//! Bevy-free reader for Bedrock behaviour packs.
//!
//! One implementation serves every consumer (architecture §2): datagen and
//! build scripts, the Bedrock-style worldgen codegen and the server, which finds
//! the packs of its world with it and lays its behaviour packs over the vanilla
//! data embedded at build time.
//!
//! 1. **Containers** ([`brarchive`], [`json`]): BDS `.brarchive` files and
//!    JSON with `//` / `/* */` comments.
//! 2. **Stacks** ([`packs`]): the layered `vanilla` / `vanilla_<version>`
//!    stack of a BDS install, or a single pack directory (bedrock-samples).
//! 3. **Family loaders** ([`actor`]): parse one document the way BDS does
//!    (parser fidelity, entities research §4.7) and emit the normalised form
//!    that the runtime decodes; the runtime never sees a raw pack spelling.
//! 4. **NBT templates** ([`nbt`], [`block_entity`]): one build-time NBT IR and
//!    lossless block-actor compiler shared by Java and Bedrock worldgen.
//!
//! 5. **Installed packs** ([`installed`], [`manifest`], [`zip`]): the packs in a
//!    server's folders, checked as files of strangers, and the ones a world uses.
//!
//! 6. **Cache** ([`cache`]): files a server derives from its inputs, for faster starts.
//!
//! The brarchive reader, JSON comment stripping and pack stack were written
//! for the Bedrock-style worldgen codegen and moved here when actor
//! definitions became their second consumer.

pub mod actor;
pub mod block_entity;
pub mod block_state;
pub mod brarchive;
pub mod cache;
pub mod error;
pub mod installed;
pub mod json;
pub mod manifest;
pub mod nbt;
pub mod packs;
pub mod zip;

pub use error::{Error, Result};
