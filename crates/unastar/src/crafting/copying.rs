//! Two of the advertised multi recipes: copying a written book onto books and
//! quills, and a banner's patterns onto a blank banner of its colour. Their
//! results depend on the originals' user data, so no recipe row describes
//! them; the UUIDs are the protocol's (public reference).
//!
//! What the client sends for them is not captured. The original is not used
//! up and stays in the grid.

use uuid::{Uuid, uuid};
use zuri_nbt::{NBTTag, tag};

use crate::item::ItemStack;
use crate::item::enchant::{item_tag, try_with_item_tag};
use crate::item::user_data::{MAX_SHOWN_BYTES, fits};
use crate::registry::ItemRegistry;
use crate::registry::item::ItemType;

const COPY_BOOK: Uuid = uuid!("d1ca6b84-338e-4f2f-9c6b-76cc8b4bd98d");
const COPY_BANNER: Uuid = uuid!("b5c5d105-75a2-4076-af2b-923ea2bf4bf0");

/// The `generation` of a copy of a copy, which cannot be copied again.
const LAST_GENERATION: i32 = 2;

/// A copying recipe with its items.
#[derive(Debug)]
pub enum Copying {
    Book {
        written: ItemType,
        writable: ItemType,
    },
    Banner {
        banner: ItemType,
    },
}

/// What a grid copies.
#[derive(Debug)]
pub struct Copies {
    pub output: ItemStack,
    /// The grid cells each craft takes one item from.
    pub used: Vec<usize>,
}

impl Copying {
    /// The copying recipe with the multi-recipe `uuid`; `None` for the other
    /// ones, and in a registry without its items.
    pub fn of(uuid: Uuid, items: &ItemRegistry) -> Option<Self> {
        if uuid == COPY_BOOK {
            Some(Self::Book {
                written: items.item_type("minecraft:written_book")?,
                writable: items.item_type("minecraft:writable_book")?,
            })
        } else if uuid == COPY_BANNER {
            Some(Self::Banner {
                banner: items.item_type("minecraft:banner")?,
            })
        } else {
            None
        }
    }

    /// What `crafts` crafts make of `grid`; `None` when it holds anything but
    /// one original and enough to copy it onto.
    pub fn copies(&self, grid: &[&ItemStack], crafts: u8) -> Option<Copies> {
        let mut original = None;
        let mut used = Vec::new();
        for (cell, stack) in grid.iter().enumerate() {
            if stack.is_empty() {
                continue;
            }
            if self.is_original(stack) {
                if original.replace(*stack).is_some() {
                    return None;
                }
            } else if self.is_blank(stack) && stack.count >= crafts {
                used.push(cell);
            } else {
                return None;
            }
        }
        let original = original?;
        // A copy multiplies whatever the original carries.
        if !original
            .nbt()
            .is_none_or(|data| fits(data, MAX_SHOWN_BYTES))
        {
            return None;
        }
        let blanks = match self {
            Self::Book { .. } => used.len(),
            // One blank banner of the same colour.
            Self::Banner { .. } if grid[*used.first()?].damage == original.damage => 1,
            Self::Banner { .. } => return None,
        };
        if used.is_empty() || used.len() != blanks {
            return None;
        }
        let count = u8::try_from(blanks).ok()?.checked_mul(crafts)?;
        if count > original.max_stack_size() {
            return None;
        }
        let copy = original.clone().with_count(count);
        let output = match self {
            Self::Book { .. } => {
                let mut book = item_tag(original)?;
                let next = NBTTag::Int(tag::Int(generation(original) + 1));
                book.0.insert("generation".to_owned(), next);
                try_with_item_tag(&copy, &book).ok()?
            }
            Self::Banner { .. } => copy,
        };
        Some(Copies { output, used })
    }

    fn is_original(&self, stack: &ItemStack) -> bool {
        match self {
            Self::Book { written, .. } => {
                is(stack, written)
                    && item_tag(stack).is_some()
                    && (0..LAST_GENERATION).contains(&generation(stack))
            }
            Self::Banner { banner } => is(stack, banner) && has_patterns(stack),
        }
    }

    fn is_blank(&self, stack: &ItemStack) -> bool {
        match self {
            Self::Book { writable, .. } => is(stack, writable),
            Self::Banner { banner } => is(stack, banner) && !has_patterns(stack),
        }
    }
}

fn is(stack: &ItemStack, item: &ItemType) -> bool {
    stack.item().is_some_and(|entry| entry.id == item.id)
}

fn generation(book: &ItemStack) -> i32 {
    match item_tag(book).and_then(|book| book.0.get("generation").cloned()) {
        Some(NBTTag::Int(generation)) => generation.0,
        _ => 0,
    }
}

fn has_patterns(banner: &ItemStack) -> bool {
    item_tag(banner).is_some_and(|design| {
        matches!(design.0.get("Patterns"), Some(NBTTag::List(patterns)) if !patterns.0.is_empty())
    })
}
