//! Filters that may also ask which block something is: `is_block` on the
//! `block` subject. What the block is depends on the component: the one that
//! hurt the mob (`minecraft:damage_sensor`) or the one it landed in
//! (`minecraft:behavior.stalk_and_pounce_on_target`).

use unastar_data::actor_components::FilterJson;
use unastar_rules::filter::{BuiltinTest, Fact, Filter, FilterContext, FilterTest, Subject};

use super::common::{FilterError, filter_with};
use crate::entity::mob::events::MobFacts;
use crate::entity::systems::BlockSource;

/// Parse a filter that may test its `block`.
pub fn block_filter(json: &FilterJson) -> Result<Filter, FilterError> {
    filter_with(json, &[BuiltinTest::IsBlock])
}

/// A mob's facts with the block (its state) a filter's `block` stands for.
/// Without one, every test of the block is false.
pub struct BlockFacts<'w> {
    pub mob: MobFacts<'w>,
    pub block: Option<u32>,
}

impl FilterContext for BlockFacts<'_> {
    fn fact(&self, subject: Subject, test: &FilterTest) -> Option<Fact> {
        if subject != Subject::Block {
            return self.mob.fact(subject, test);
        }
        if test.builtin()? != BuiltinTest::IsBlock {
            return None;
        }
        let block = self.mob.world.registry().get_by_runtime_id(self.block?)?;
        let want = test.value.as_str()?;
        let named = block.string_id.as_str() == want
            || block.string_id.strip_prefix("minecraft:") == Some(want);
        Some(Fact::Matches(named))
    }
}
