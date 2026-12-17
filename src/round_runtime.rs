//! First-round start clock, independent of rendering and simulation wall time.
//! This diagnostic models MUGEN's 0 -> 1 -> 2 start phases, not round endings.
use crate::catalog::Def;

/// Fight.def [Round] values are simulation ticks, not wall-clock seconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RoundTiming {
    pub start_wait: u32,
    pub intro_wait: u32,
    pub control_wait: u32,
}
impl Default for RoundTiming {
    fn default() -> Self {
        Self {
            start_wait: 30,
            intro_wait: 70,
            control_wait: 30,
        }
    }
}
impl RoundTiming {
    pub fn from_def(def: &Def) -> Self {
        let default = Self::default();
        let get = |key, fallback| {
            def.get("round", key)
                .and_then(|raw| raw.trim().parse::<i64>().ok())
                .map(|n| n.clamp(0, 36_000) as u32)
                .unwrap_or(fallback)
        };
        Self {
            start_wait: get("start.waittime", default.start_wait),
            intro_wait: get("intro.time", default.intro_wait),
            control_wait: get("ctrl.time", default.control_wait),
        }
    }
    fn bounded(self) -> Self {
        // At least one startup tick lets authored initialization execute even
        // in a motif with all announcement durations set to zero.
        Self {
            start_wait: self.start_wait.clamp(1, 36_000),
            intro_wait: self.intro_wait.min(36_000),
            control_wait: self.control_wait.min(36_000),
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoundPhase {
    PreIntro,
    Intro,
    ControlDelay,
    Active,
}
impl RoundPhase {
    pub fn state(self) -> i32 {
        match self {
            Self::PreIntro => 0,
            Self::Intro => 1,
            Self::ControlDelay | Self::Active => 2,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::PreIntro => "PRE-INTRO",
            Self::Intro => "INTRO",
            Self::ControlDelay => "FIGHT CALL",
            Self::Active => "ACTIVE",
        }
    }
}
#[derive(Debug, Default)]
pub(crate) struct RoundEvents {
    pub place: bool,
    pub release: bool,
}
#[derive(Debug)]
pub(crate) struct RoundClock {
    pub phase: RoundPhase,
    pub elapsed: u64,
    quiet: u32,
    timing: RoundTiming,
    pub scripted: bool,
}
impl RoundClock {
    pub fn new(timing: Option<RoundTiming>) -> Self {
        Self {
            phase: if timing.is_some() {
                RoundPhase::PreIntro
            } else {
                RoundPhase::Active
            },
            elapsed: 0,
            quiet: 0,
            timing: timing.unwrap_or_default().bounded(),
            scripted: timing.is_some(),
        }
    }

    /// Consume the previous tick's shared intro assertion BEFORE running
    /// characters. The original round-state machine is evaluated before
    /// player updates. Every tick re-evaluates the global assertion.
    pub fn begin(&mut self, asserted: bool) -> RoundEvents {
        let mut events = RoundEvents::default();
        if self.phase == RoundPhase::PreIntro && self.elapsed >= u64::from(self.timing.start_wait) {
            self.phase = RoundPhase::Intro;
            self.elapsed = 0;
            self.quiet = 0;
        }
        if self.phase == RoundPhase::Intro {
            if asserted {
                self.quiet = 0;
            }
            // An asserted intro always holds the round, including when the
            // configured non-asserted wait is zero.
            if !asserted && self.quiet >= self.timing.intro_wait {
                self.phase = RoundPhase::ControlDelay;
                self.elapsed = 0;
                events.place = true;
            } else {
                self.quiet = self.quiet.saturating_add(1);
            }
        }
        if self.phase == RoundPhase::ControlDelay
            && self.elapsed >= u64::from(self.timing.control_wait)
        {
            self.phase = RoundPhase::Active;
            self.elapsed = 0;
            events.release = true;
        }
        events
    }
    pub fn end(&mut self) {
        self.elapsed = self.elapsed.saturating_add(1);
    }
}
