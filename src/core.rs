//! Deterministic integer-only demonstration state and a rational fixed-step clock.
use std::time::Duration;

pub const TICKS_PER_SECOND: u64 = 60;
pub const MAX_CATCH_UP: u32 = 8;
pub const LOGICAL_WIDTH: u32 = 640;
pub const LOGICAL_HEIGHT: u32 = 480;

pub const MIN_X: i32 = 36;
pub const MAX_X: i32 = 604;
pub const MIN_Y: i32 = 234;
pub const MAX_Y: i32 = 384;

#[derive(Debug, Default)]
pub struct FixedClock {
    remainder: u128,
    pub dropped_ticks: u64,
}

impl FixedClock {
    /// Accumulate fractional ticks without rounding 1/60 second to a duration.
    /// Excess backlog is dropped explicitly and counted, never simulated forever.
    pub fn advance(&mut self, elapsed: Duration) -> u32 {
        const UNITS_PER_TICK: u128 = 1_000_000_000;
        let units = self.remainder + elapsed.as_nanos() * u128::from(TICKS_PER_SECOND);
        let due = units / UNITS_PER_TICK;
        self.remainder = units % UNITS_PER_TICK;
        let run = due.min(u128::from(MAX_CATCH_UP));
        let dropped = (due - run).min(u128::from(u64::MAX)) as u64;
        self.dropped_ticks = self.dropped_ticks.saturating_add(dropped);
        run as u32
    }

    pub fn reset_fraction(&mut self) {
        self.remainder = 0;
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct TickInput {
    pub left: bool,
    pub right: bool,
    pub up: bool,
    pub down: bool,
    pub click: Option<(i32, i32)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Demo {
    pub tick: u64,
    pub x: i32,
    pub y: i32,
}

impl Default for Demo {
    fn default() -> Self {
        Self {
            tick: 0,
            x: 320,
            y: 306,
        }
    }
}

impl Demo {
    pub fn step(&mut self, input: TickInput) {
        let dx = i32::from(input.right) - i32::from(input.left);
        let dy = i32::from(input.down) - i32::from(input.up);
        if let Some((x, y)) = input.click {
            self.x = x.clamp(MIN_X, MAX_X);
            self.y = y.clamp(MIN_Y, MAX_Y);
        }
        self.x = (self.x + dx * 3).clamp(MIN_X, MAX_X);
        self.y = (self.y + dy * 3).clamp(MIN_Y, MAX_Y);
        self.tick = self.tick.wrapping_add(1);
    }

    /// Stable demonstration-state fingerprint; not yet a full game replay format.
    pub fn fingerprint(self) -> u64 {
        let mut hash = 0xcbf29ce484222325_u64;
        for byte in self
            .tick
            .to_le_bytes()
            .into_iter()
            .chain(self.x.to_le_bytes())
            .chain(self.y.to_le_bytes())
        {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x100000001b3);
        }
        hash
    }
}

pub fn scripted_input(tick: u64) -> TickInput {
    TickInput {
        right: tick % 240 < 120,
        left: tick % 240 >= 120,
        up: tick % 180 < 45,
        down: (45..90).contains(&(tick % 180)),
        ..TickInput::default()
    }
}

pub fn run_headless(ticks: u64) -> Demo {
    let mut demo = Demo::default();
    for tick in 0..ticks {
        demo.step(scripted_input(tick));
    }
    demo
}

/// Convert window coordinates to the same 4:3 letterboxed logical space used by the renderer.
/// Returns None for black bars, invalid window sizes, NaN and out-of-bounds inputs.
pub fn logical_point(size: (u32, u32), x: f32, y: f32) -> Option<(i32, i32)> {
    let (width, height) = (size.0 as f32, size.1 as f32);
    if width <= 0.0 || height <= 0.0 || !x.is_finite() || !y.is_finite() {
        return None;
    }
    let scale = (width / LOGICAL_WIDTH as f32).min(height / LOGICAL_HEIGHT as f32);
    let left = (width - LOGICAL_WIDTH as f32 * scale) / 2.0;
    let top = (height - LOGICAL_HEIGHT as f32 * scale) / 2.0;
    let x = (x - left) / scale;
    let y = (y - top) / scale;
    if (0.0..LOGICAL_WIDTH as f32).contains(&x) && (0.0..LOGICAL_HEIGHT as f32).contains(&y) {
        Some((x.floor() as i32, y.floor() as i32))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sixty_ticks_from_a_second_in_ten_chunks() {
        let mut clock = FixedClock::default();
        let ticks: u32 = (0..10)
            .map(|_| clock.advance(Duration::from_millis(100)))
            .sum();
        assert_eq!(ticks, 60);
        assert_eq!(clock.dropped_ticks, 0);
    }

    #[test]
    fn catchup_is_bounded() {
        let mut clock = FixedClock::default();
        assert_eq!(clock.advance(Duration::from_secs(10)), MAX_CATCH_UP);
        assert_eq!(clock.dropped_ticks, 600 - u64::from(MAX_CATCH_UP));
    }

    #[test]
    fn headless_deterministic_and_bounded() {
        let a = run_headless(600);
        assert_eq!(a, run_headless(600));
        assert_eq!(a.tick, 600);
        assert_eq!(a.fingerprint(), run_headless(600).fingerprint());
        assert!((MIN_X..=MAX_X).contains(&a.x));
        assert!((MIN_Y..=MAX_Y).contains(&a.y));
    }

    #[test]
    fn coordinate_mapping_respects_letterbox() {
        assert_eq!(logical_point((1280, 720), 640.0, 360.0), Some((320, 240)));
        assert_eq!(logical_point((1280, 720), 10.0, 360.0), None);
        assert_eq!(logical_point((640, 480), 200.0, 100.0), Some((200, 100)));
        assert_eq!(logical_point((0, 0), 0.0, 0.0), None);
        assert_eq!(logical_point((640, 480), f32::NAN, 0.0), None);
    }

    #[test]
    fn move_and_click_happen_in_tick() {
        let mut demo = Demo::default();
        demo.step(TickInput {
            click: Some((999, -5)),
            ..TickInput::default()
        });
        assert_eq!((demo.x, demo.y), (MAX_X, MIN_Y));
        demo.step(TickInput {
            left: true,
            ..TickInput::default()
        });
        assert_eq!(demo.x, MAX_X - 3);
    }
}
