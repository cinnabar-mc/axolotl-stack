//! The paintings: their names on the wire and in saved worlds and their
//! sizes in blocks (`data/paintings.json`, which names its sources).

use std::sync::LazyLock;

use serde::Deserialize;

/// What a painting shows.
#[derive(Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Motif {
    pub name: String,
    /// Blocks it is wide and high.
    pub width: u8,
    pub height: u8,
    /// The painting item never places it.
    #[serde(default)]
    pub by_command_only: bool,
}

#[derive(Deserialize)]
struct Table {
    motifs: Vec<Motif>,
}

static MOTIFS: LazyLock<Vec<Motif>> = LazyLock::new(|| {
    serde_json::from_str::<Table>(include_str!("../data/paintings.json"))
        .expect("embedded paintings decode")
        .motifs
});

/// Every painting.
pub fn motifs() -> &'static [Motif] {
    &MOTIFS
}

/// The painting called `name`.
pub fn by_name(name: &str) -> Option<&'static Motif> {
    MOTIFS.iter().find(|motif| motif.name == name)
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    /// The atlas of the paintings from before 1.21.
    const ATLAS: &str = "kz";

    /// Width and height of a PNG, from its header.
    fn png_size(path: &Path) -> (u32, u32) {
        let bytes = std::fs::read(path).unwrap();
        let word = |at: usize| u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap());
        (word(16), word(20))
    }

    #[test]
    fn paintings_with_their_own_texture_have_its_size() {
        if !crate::runtime::test_pack() {
            return;
        }
        let textures = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("data/vanilla_bp/resource_pack/textures/painting");
        let mut seen = 0;
        for file in std::fs::read_dir(textures).unwrap() {
            let path = file.unwrap().path();
            if path.extension().is_none_or(|extension| extension != "png") {
                continue;
            }
            let name = path.file_stem().unwrap().to_str().unwrap();
            if name == ATLAS {
                continue;
            }
            let motif = by_name(name).unwrap_or_else(|| panic!("{name} is a painting"));
            let size = (u32::from(motif.width) * 16, u32::from(motif.height) * 16);
            assert_eq!(png_size(&path), size, "{name}");
            seen += 1;
        }
        // The rest are the paintings of the atlas, named in capitals.
        let in_atlas = motifs()
            .iter()
            .filter(|motif| motif.name.starts_with(|c: char| c.is_ascii_uppercase()))
            .count();
        assert_eq!(seen + in_atlas, motifs().len());
    }
}
