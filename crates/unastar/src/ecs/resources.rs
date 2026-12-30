//! Global ECS resources.

use std::collections::BTreeMap;

use bevy_ecs::prelude::*;

/// Current game tick counter. It counts server ticks, whatever dimensions ran
/// in them: `GameServer::tick` advances it after the last one.
#[derive(Resource, Default)]
pub struct TickCounter {
    pub current: u64,
}

impl TickCounter {
    pub fn increment(&mut self) {
        self.current = self.current.wrapping_add(1);
    }

    pub fn get(&self) -> u64 {
        self.current
    }
}

/// Real time since the server started, as of this tick. Ticks are no clock: a
/// server that falls behind skips them.
#[derive(Resource, Default, Debug)]
pub struct RealTime {
    now: std::time::Duration,
    /// Of the tick before.
    before: std::time::Duration,
    measured: Option<std::time::Duration>,
}

impl RealTime {
    pub fn now(&self) -> std::time::Duration {
        self.now
    }

    /// The time since the tick before.
    pub fn passed(&self) -> std::time::Duration {
        self.now.saturating_sub(self.before)
    }

    /// The server loop's clock, for the tick that follows.
    pub fn measure(&mut self, since_start: std::time::Duration) {
        self.measured = Some(since_start);
    }

    /// A server tick begins, for all dimensions: at the measured time, or 50 ms
    /// after the last one where nobody measures (tests that call ticks
    /// themselves).
    pub fn pass(&mut self) {
        self.before = self.now;
        self.now = match self.measured.take() {
            Some(measured) => measured.max(self.now),
            None => self.now + std::time::Duration::from_millis(50),
        };
    }
}

/// When each stage of the current tick began, so a slow tick can say which
/// stage was slow. Marker systems between the tick's system sets (and between
/// the chunk systems) record a stage's name as it starts.
#[derive(Resource, Default, Debug)]
pub struct TickStages {
    marks: Vec<(&'static str, std::time::Instant)>,
}

impl TickStages {
    /// Forget the previous tick's marks.
    pub fn begin(&mut self) {
        self.marks.clear();
    }

    /// Stage `name` starts now.
    pub fn mark(&mut self, name: &'static str) {
        self.mark_at(name, std::time::Instant::now());
    }

    /// Stage `name` started at `at`, after the stages marked before.
    pub fn mark_at(&mut self, name: &'static str, at: std::time::Instant) {
        self.marks.push((name, at));
    }

    /// Appends the marks of `other` that are not older than `start`.
    pub fn extend_since(&mut self, other: &Self, start: std::time::Instant) {
        let marks = other.marks.iter().filter(|&&(_, at)| at >= start);
        self.marks.extend(marks);
    }

    /// Each stage's duration, in tick order: from its mark to the next one,
    /// the last stage ending at `end`.
    pub fn durations(&self, end: std::time::Instant) -> Vec<(&'static str, std::time::Duration)> {
        self.marks
            .iter()
            .enumerate()
            .map(|(index, &(name, start))| {
                let until = self.marks.get(index + 1).map_or(end, |&(_, next)| next);
                (name, until.saturating_duration_since(start))
            })
            .collect()
    }

    /// A stage can resume after another system or in another dimension.
    pub(crate) fn totals(
        &self,
        end: std::time::Instant,
    ) -> BTreeMap<&'static str, std::time::Duration> {
        let mut totals = BTreeMap::new();
        for (name, duration) in self.durations(end) {
            *totals.entry(name).or_default() += duration;
        }
        totals
    }

    /// The `count` slowest stages, slowest first, as `name=ms` text.
    pub fn slowest(&self, end: std::time::Instant, count: usize) -> String {
        let mut stages: Vec<_> = self.totals(end).into_iter().collect();
        stages.sort_by_key(|&(_, duration)| std::cmp::Reverse(duration));
        stages
            .iter()
            .take(count)
            .map(|(name, duration)| format!("{name}={:.1}", duration.as_secs_f64() * 1e3))
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// A system that marks the start of stage `name` in [`TickStages`].
pub fn stage_marker(name: &'static str) -> impl FnMut(ResMut<TickStages>) {
    move |mut stages: ResMut<TickStages>| stages.mark(name)
}

/// Keep the markers inside the exclusive system so no other chain can run between them.
pub(crate) fn entity_stage<M>(
    name: &'static str,
    system: impl IntoSystem<(), (), M>,
) -> impl System<In = (), Out = ()> {
    let wrapped = IntoSystem::into_system(
        stage_marker(name)
            .pipe(system)
            .pipe(stage_marker("entities")),
    );
    debug_assert!(wrapped.is_exclusive());
    wrapped
}
