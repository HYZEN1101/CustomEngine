//! Original bounded two-root combat data. AIR overlap alone is not a hit.
//! Standalone projectiles and helper attacks use the same hit payloads.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Attr {
    states: u8,
    attacks: u16,
}
fn state_mask(raw: &str) -> Option<u8> {
    let mut mask = 0;
    for c in raw.trim().to_ascii_lowercase().chars() {
        mask |= match c {
            's' => 1,
            'c' => 2,
            'a' => 4,
            _ => return None,
        };
    }
    (mask != 0).then_some(mask)
}
fn attack_mask(raw: &str) -> Option<u16> {
    let s = raw.trim().to_ascii_lowercase();
    let b = s.as_bytes();
    if b.len() != 2 {
        return None;
    }
    let strength = match b[0] {
        b'n' => 1,
        b's' => 2,
        b'h' => 4,
        b'a' => 7,
        _ => return None,
    };
    let offset = match b[1] {
        b'a' => 0,
        b't' => 3,
        b'p' => 6,
        _ => return None,
    };
    Some(strength << offset)
}
impl Attr {
    pub fn parse(raw: &str) -> Option<Self> {
        let mut parts = raw.split(',');
        let states = state_mask(parts.next()?)?;
        let mut attacks = 0;
        for part in parts {
            attacks |= attack_mask(part)?;
        }
        Some(Self { states, attacks })
    }
    /// Legacy HitDefs allow an omitted state prefix (e.g. ", NT").
    /// Current StateType supplies those bits at contact; filters still use strict parse.
    pub fn parse_hitdef(raw: &str) -> Option<Self> {
        if raw.trim_start().starts_with(',') {
            let mut attr = Self::parse(&format!("S{raw}"))?;
            attr.states = 0;
            Some(attr)
        } else {
            Self::parse(raw)
        }
    }
    pub fn throw(self) -> bool {
        self.attacks != 0 && self.attacks & !0b111000 == 0
    }
    pub fn matches(self, other: Self) -> bool {
        self.states & other.states != 0 && self.attacks & other.attacks != 0
    }
    /// Legacy root HitDefs use the current state type for vulnerability checks.
    pub fn with_state(self, state: char) -> Self {
        Self {
            states: match state {
                's' => 1,
                'c' => 2,
                'a' => 4,
                _ => 0,
            },
            ..self
        }
    }
    pub fn with_default_state(self, state: char) -> Self {
        if self.states == 0 {
            self.with_state(state)
        } else {
            self
        }
    }
    pub fn air(self) -> bool {
        self.states & 4 != 0
    }
    pub fn direct(self) -> bool {
        self.attacks != 0 && !self.throw()
    }
}
#[derive(Clone, Copy, Debug)]
pub struct HitFlags {
    mask: u8,
    require_hit: Option<bool>,
}
impl HitFlags {
    pub fn parse(raw: &str) -> Option<Self> {
        let mut f = Self {
            mask: 0,
            require_hit: None,
        };
        for c in raw.trim().to_ascii_lowercase().chars() {
            match c {
                'h' => f.mask |= 1,
                'l' => f.mask |= 2,
                'm' => f.mask |= 3,
                'a' => f.mask |= 4,
                'f' => f.mask |= 8,
                'd' => f.mask |= 16,
                'p' => f.mask |= 32, // Projectile interaction alone is deferred.
                '+' => f.require_hit = Some(true),
                '-' => f.require_hit = Some(false),
                _ => return None,
            }
        }
        Some(f)
    }
    pub fn permits(self, state: char, hit: bool, fall: bool) -> bool {
        if self.require_hit.is_some_and(|h| h != hit) {
            return false;
        }
        // F is an additional requirement, not a substitute for A/H/L/D.
        if fall && self.mask & 8 == 0 {
            return false;
        }
        self.mask
            & match state {
                's' => 1,
                'c' => 2,
                'a' => 4,
                'l' => 16,
                _ => 0,
            }
            != 0
    }
}
#[derive(Clone, Copy, Debug)]
pub struct Filter {
    pub attr: Attr,
    pub allow: bool,
    pub remaining: u32,
}
impl Filter {
    pub fn permits(self, attr: Attr) -> bool {
        if self.remaining == 0 {
            return true;
        }
        let stance = self.attr.states & attr.states != 0;
        let attack = self.attr.attacks & attr.attacks != 0;
        if self.allow {
            stance && attack
        } else {
            !stance && !attack
        }
    }
}
/// Guard properties are selected independently from ordinary hit data.
#[derive(Clone, Copy, Debug)]
pub struct GuardData {
    pub flags: HitFlags,
    pub damage: i32,
    pub pause: [u32; 2],
    pub velocity: [[f64; 2]; 2],
    pub time: u32,
    pub slide: u32,
    pub ctrl_time: [u32; 2],
    pub power: [i32; 2],
    pub kill: bool,
}
/// An AIR action in the attacker's own archive or the motif fightfx archive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SparkRef {
    pub action: i32,
    pub common: bool,
}
#[derive(Clone, Copy, Debug)]
pub struct Hit {
    pub(crate) palette: crate::state_runtime::TimedPalette,
    pub draw_priority: [i32; 2],
    pub sounds: [Option<crate::audio::SoundRef>; 2],
    pub sparks: [Option<SparkRef>; 2],
    pub spark_xy: [f64; 2],
    pub min_dist: [Option<f64>; 2],
    pub max_dist: [Option<f64>; 2],
    pub snap_time: i32,
    pub attr: Attr,
    pub p1_state: i32,
    pub p1_owner: usize,
    pub p1_facing: i32,
    pub p1_get_p2_facing: i32,
    pub p2_facing: i32,
    pub p2_state: i32,
    pub p2_owner: usize,
    pub id: i32,
    pub chain_id: i32,
    pub no_chain: [i32; 2],
    pub affects_enemy: bool,
    pub flags: HitFlags,
    pub guard: GuardData,
    pub corner_push: [f64; 5],
    pub damage: i32,
    pub pause: [u32; 2],
    pub velocity: [[f64; 2]; 2],
    pub time: [u32; 2],
    pub slide: u32,
    pub anim: [i32; 2],
    pub hit_type: [i32; 2],
    pub fall: bool,
    pub air_fall: bool,
    pub fall_data: FallData,
    pub force_no_fall: bool,
    pub fall_anim: i32,
    pub kill: bool,
    pub force_stand: bool,
    pub numhits: i32,
    pub power: [i32; 2],
    pub yaccel: f64,
    pub consumed: bool,
}
/// Fall properties belong to the incoming hit, not the character animation.
#[derive(Clone, Copy, Debug)]
pub struct FallData {
    pub x: Option<f64>,
    pub y: f64,
    pub recover: bool,
    pub recovery_ticks: u32,
    pub damage: i32,
    pub kill: bool,
}
impl Default for FallData {
    fn default() -> Self {
        Self {
            x: None,
            y: -4.5,
            recover: true,
            recovery_ticks: 4,
            damage: 0,
            kill: true,
        }
    }
}
#[derive(Clone, Copy, Debug)]
pub struct GetHit {
    pub guarded: bool,
    pub ctrl_time: u32,
    pub damage: i32,
    pub velocity: [f64; 2],
    pub shake: u32,
    pub time: i32,
    pub slide: u32,
    pub anim: i32,
    pub ground_type: i32,
    pub air_type: i32,
    pub fall: bool,
    pub fall_data: FallData,
    pub fall_time: u32,
    pub fall_count: u32,
    pub down_remaining: u32,
    pub yaccel: f64,
    pub count: i32,
    pub id: i32,
    pub has_attacker: bool,
}
impl Default for GetHit {
    fn default() -> Self {
        Self {
            guarded: false,
            ctrl_time: 0,
            damage: 0,
            velocity: [0.; 2],
            shake: 0,
            time: -1,
            slide: 0,
            anim: 0,
            ground_type: 1,
            air_type: 1,
            fall: false,
            fall_data: FallData::default(),
            fall_time: 0,
            fall_count: 0,
            down_remaining: 60,
            yaccel: 0.35,
            count: 0,
            id: 0,
            has_attacker: false,
        }
    }
}
#[derive(Clone, Copy, Debug)]
pub struct ProjectileEvent {
    pub id: i32,
    pub kind: u8,
    pub tick: u64,
}
#[derive(Debug, Default)]
pub struct Combat {
    pub projectile_event: Option<ProjectileEvent>,
    pub enabled: bool,
    pub attack: Option<Hit>,
    pub guard_dist: Option<f64>,
    pub filters: [Option<Filter>; 2],
    pub incoming: GetHit,
    pub pause: u32,
    pub contact: u32,
    pub guarded_contact: bool,
    pub blocks: u32,
    pub count: i32,
    pub hits: u32,
    pub damage_taken: u64,
}
impl Combat {
    pub fn filters_allow(&self, attr: Attr) -> bool {
        attr.states != 0 && self.filters.into_iter().flatten().all(|f| f.permits(attr))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn falling_requires_f_and_the_current_posture() {
        for (flag, stance, hit, fall, expected) in [
            ("F", 'a', true, true, false),
            ("AF", 'a', true, true, true),
            ("A", 'a', true, true, false),
            ("MF", 'c', true, true, true),
            ("DF", 'l', true, true, true),
            ("D", 'l', true, true, false),
            ("M-", 's', true, false, false),
            ("M+", 's', false, false, false),
            ("M+", 's', true, false, true),
            ("MAP", 's', false, false, true),
            ("P", 's', false, false, false),
        ] {
            assert_eq!(
                HitFlags::parse(flag).unwrap().permits(stance, hit, fall),
                expected,
                "{flag}"
            );
        }
    }

    #[test]
    fn legacy_vulnerability_masks_check_stance_and_attack_independently() {
        let f = Filter {
            attr: Attr::parse("S,NA").unwrap(),
            allow: false,
            remaining: 1,
        };
        assert!(!f.permits(Attr::parse("S,SA").unwrap()));
        assert!(!f.permits(Attr::parse("A,NA").unwrap()));
        assert!(f.permits(Attr::parse("A,SA").unwrap()));
        let f = Filter {
            attr: Attr::parse("S").unwrap(),
            ..f
        };
        assert!(f.permits(Attr::parse("A,NA").unwrap()));
        assert!(!f.permits(Attr::parse("S,NA").unwrap()));
        let f = Filter {
            allow: true,
            attr: Attr::parse("S,NA").unwrap(),
            ..f
        };
        assert!(!f.permits(Attr::parse("A,NA").unwrap()));
        assert!(f.permits(Attr::parse("A,NA").unwrap().with_state('s')));
    }
}
