//! Original bounded two-root combat data. AIR overlap alone is not a hit.
//! No projectiles, helpers, throws, custom state ownership, or guard yet.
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
        if attacks == 0 {
            attacks = 511;
        }
        Some(Self { states, attacks })
    }
    pub fn matches(self, other: Self) -> bool {
        self.states & other.states != 0 && self.attacks & other.attacks != 0
    }
    pub fn direct(self) -> bool {
        self.attacks & !7 == 0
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
        self.mask
            & match state {
                's' => 1,
                'c' => 2,
                'a' if fall => 8,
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
        self.remaining == 0 || self.attr.matches(attr) == self.allow
    }
}
#[derive(Clone, Copy, Debug)]
pub struct Hit {
    pub attr: Attr,
    pub flags: HitFlags,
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
}
impl Default for GetHit {
    fn default() -> Self {
        Self {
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
            id: -1,
        }
    }
}
#[derive(Debug, Default)]
pub struct Combat {
    pub enabled: bool,
    pub attack: Option<Hit>,
    pub filters: [Option<Filter>; 2],
    pub incoming: GetHit,
    pub pause: u32,
    pub contact: u32,
    pub count: i32,
    pub hits: u32,
    pub damage_taken: u64,
}
impl Combat {
    pub fn filters_allow(&self, attr: Attr) -> bool {
        self.filters.into_iter().flatten().all(|f| f.permits(attr))
    }
}
