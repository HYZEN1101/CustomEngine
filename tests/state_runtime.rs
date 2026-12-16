use custom_engine::{
    catalog::Def,
    command::{CommandBank, CommandState, InputFrame, button_bit},
    expression::Value,
    expression_import::CompiledTriggers,
    scene::animations,
    script::CharacterScripts,
    state_runtime::{LiveMatch, RuntimeProgram},
};
use std::{fs, path::PathBuf, sync::Arc};
struct Fixture(PathBuf);
impl Fixture {
    fn new(cns: &str, common: &str) -> Self {
        let root = std::env::temp_dir().join(format!(
            "ce-state-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&root).unwrap();
        fs::write(
            root.join("test.def"),
            "[Files]\ncns=test.cns\nst=test.cns\ncmd=test.cmd\nstcommon=common.cns",
        )
        .unwrap();
        fs::write(root.join("test.cns"), cns).unwrap();
        fs::write(root.join("common.cns"), common).unwrap();
        fs::write(
            root.join("test.cmd"),
            r#"
[Command]
name="tap"
command=a
buffer.time=1
[Statedef -1]
[State -1, attack]
type=ChangeState
triggerall=ctrl
trigger1=command = "tap"
value=200
"#,
        )
        .unwrap();
        Self(root)
    }
    fn build(&self) -> (LiveMatch, [CommandState; 2]) {
        self.build_with("[Begin Action 0]\n0,0,0,0,2\n[Begin Action 200]\n0,0,0,0,2\n0,1,0,0,2\n[Begin Action 201]\n0,2,0,0,-1", [1.,1.])
    }
    fn build_with(&self, air: &str, scales: [f64; 2]) -> (LiveMatch, [CommandState; 2]) {
        let scripts = CharacterScripts::load(&self.0, &self.0.join("test.def"), &|| false).unwrap();
        let cmds = Arc::new(CommandBank::compile(&scripts, &|| false).unwrap());
        let trig = Arc::new(CompiledTriggers::compile(&scripts, &|| false).unwrap());
        let p = Arc::new(
            RuntimeProgram::build(&scripts, trig, animations(&Def::parse(air)), &|| false).unwrap(),
        );
        (
            LiveMatch::new(
                [p.clone(), p],
                [(-20., 0.), (20., 0.)],
                [1, -1],
                scales,
                [0, 0],
            ),
            [CommandState::new(cmds.clone()), CommandState::new(cmds)],
        )
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn tick(m: &mut LiveMatch, c: &mut [CommandState; 2], buttons: [u16; 2]) {
    for i in 0..2 {
        c[i].advance(
            InputFrame {
                buttons: buttons[i],
                ..Default::default()
            },
            m.actors[i].facing,
        );
    }
    m.advance([Some(&c[0]), Some(&c[1])]);
}
fn var(m: &LiveMatch, i: usize, n: i32) -> i32 {
    m.actors[i].vars.read("var", n).unwrap().integer().unwrap()
}
#[test]
fn real_commands_drive_state_entry_animation_and_return() {
    let f = Fixture::new(
        r#"
[Data]
life=1250
[Statedef 0]
type=S
movetype=I
physics=S
anim=0
ctrl=1
velset=0,0
[Statedef 200]
type=S
movetype=A
physics=N
anim=200
ctrl=0
velset=2,0
[State 200, entry]
type=VarAdd
trigger1=Time=0
v=0
value=1
[State 200, second frame]
type=VarSet
trigger1=AnimElem=2
v=1
value=7
[State 200, return]
type=ChangeState
trigger1=AnimTime=0
value=0
"#,
        "[Statedef 0]\nanim=201\nctrl=0",
    );
    let (mut m, mut c) = f.build();
    assert_eq!(m.actors[0].life, 1250);
    assert_eq!(m.programs[0].excluded_duplicates, 1);
    tick(&mut m, &mut c, [0, 0]);
    tick(&mut m, &mut c, [button_bit('a'), 0]);
    assert_eq!(
        (m.actors[0].state, m.actors[0].anim, m.actors[0].ctrl),
        (200, 200, false)
    );
    assert_eq!(m.actors[0].position[0], -18.);
    assert_eq!(m.actors[1].state, 0);
    assert_eq!(var(&m, 0, 0), 1);
    for _ in 0..6 {
        tick(&mut m, &mut c, [0, 0]);
    }
    assert_eq!(m.actors[0].state, 0);
    assert_eq!(var(&m, 0, 1), 7);
    assert_eq!(var(&m, 1, 0), 0);
    assert_eq!(m.stats[0].transitions, 2);
    assert_eq!(m.stats[0].errors, 0);
}
#[test]
fn order_persistence_and_atomic_invalid_destination() {
    let f = Fixture::new(
        r#"
[Statedef -3]
[State -3, once]
type=VarAdd
trigger1=1
persistent=0
v=1
value=1
[Statedef -2]
[State -2, every third tick]
type=VarAdd
trigger1=var(1)=1
persistent=3
v=2
value=1
[Statedef 0]
anim=0
ctrl=1
[State 0, change invalid]
type=ChangeState
trigger1=1
value=999
ctrl=0
[State 0, unsupported]
type=Helper
trigger1=var(3):=99
[State 0, unknown trigger]
type=VarSet
trigger1=UnknownQuery
v=3
value=9
[State 0, supported null assignment]
type=Null
trigger1=var(4):=5
"#,
        "",
    );
    let (mut m, mut c) = f.build();
    for _ in 0..8 {
        tick(&mut m, &mut c, [0, 0]);
    }
    assert!(m.actors[0].ctrl);
    assert_eq!(m.actors[0].state, 0);
    assert_eq!(var(&m, 0, 1), 1);
    assert_eq!(var(&m, 0, 2), 3);
    assert_eq!(var(&m, 0, 3), 0);
    assert_eq!(var(&m, 0, 4), 5);
    assert_eq!(m.stats[0].errors, 16);
    assert!(m.diagnostics.len() <= 32);
    assert_eq!(m.stats[0].skipped, 8);
}
#[test]
fn positive_transition_stops_old_state_and_new_time_zero_runs_next_tick() {
    let f = Fixture::new(
        r#"
[Statedef 0]
anim=0
ctrl=0
[State 0, transition]
type=ChangeState
trigger1=1
value=200
[State 0, must not run]
type=VarSet
trigger1=1
v=0
value=99
[Statedef 200]
anim=201
[State 200, one tick]
type=VarAdd
trigger1=Time=0
v=0
value=2
[State 200, animation]
type=ChangeAnim
trigger1=Time=1
value=200
elem=2
[State 200, position]
type=PosAdd
trigger1=Time=1
x=3
y=-5
"#,
        "",
    );
    let (mut m, mut c) = f.build();
    tick(&mut m, &mut c, [0, 0]);
    assert_eq!(m.actors[0].state, 200);
    assert_eq!(m.actors[0].time, 0);
    assert_eq!(var(&m, 0, 0), 0);
    tick(&mut m, &mut c, [0, 0]);
    assert_eq!(var(&m, 0, 0), 2);
    tick(&mut m, &mut c, [0, 0]);
    assert_eq!(m.actors[0].anim_elapsed, 2);
    assert_eq!(m.actors[0].position, [-17., -5.]);
    assert_eq!(m.actors[1].position, [17., -5.]);
}
#[test]
fn controller_budget_and_repeatable_reset() {
    let mut script = String::from("[Statedef 0]\nanim=0\nctrl=0\n");
    for i in 0..2300 {
        script.push_str(&format!(
            "[State 0, {i}]\ntype=VarAdd\ntrigger1=1\nv=0\nvalue=1\n"
        ));
    }
    let f = Fixture::new(&script, "");
    let (mut m, mut c) = f.build();
    tick(&mut m, &mut c, [0, 0]);
    assert!(m.stats[0].budget_ticks > 0);
    assert!(m.stats[0].visited <= 2048);
    let (mut replay, mut c2) = f.build();
    tick(&mut replay, &mut c2, [0, 0]);
    assert_eq!(
        m.actors[0].vars.read("var", 0).unwrap(),
        replay.actors[0].vars.read("var", 0).unwrap()
    );
    assert_ne!(m.actors[0].vars.read("var", 0).unwrap(), Value::Int(0));
}

#[test]
fn physics_uses_authored_friction_and_applies_air_gravity_then_landing() {
    let f = Fixture::new(
        r#"
[Movement]
yaccel=2
stand.friction=0.5
stand.friction.threshold=0
crouch.friction=0.25
crouch.friction.threshold=0
[Statedef 0]
type=S
physics=S
anim=0
ctrl=0
velset=4,0
[State 0, jump]
type=ChangeState
trigger1=time=2
value=50
[Statedef 50]
type=A
physics=A
anim=201
velset=0,-4
[Statedef 52]
type=S
physics=S
anim=0
ctrl=1
velset=0,0
[State 52, mark]
type=VarAdd
trigger1=time=0
v=0
value=1
"#,
        "",
    );
    let (mut m, mut c) = f.build();
    for _ in 0..2 {
        tick(&mut m, &mut c, [0, 0]);
    }
    assert_eq!(m.actors[0].velocity[0], 1.);
    // Jump starts with authored negative velocity; acceleration changes the
    // next tick's velocity. Landing enters authored state 52 at time zero.
    tick(&mut m, &mut c, [0, 0]);
    assert_eq!(m.actors[0].state, 50);
    assert_eq!(m.actors[0].position[1], -4.);
    assert_eq!(m.actors[0].velocity[1], -2.);
    for _ in 0..4 {
        tick(&mut m, &mut c, [0, 0]);
    }
    assert_eq!(m.actors[0].state, 52);
    assert_eq!(m.actors[0].time, 0);
    assert_eq!(m.actors[0].position[1], 0.);
    assert_eq!(m.actors[0].velocity[1], 0.);
    assert_eq!(m.stats[0].landings, 1);
    assert_eq!(var(&m, 0, 0), 0);
    tick(&mut m, &mut c, [0, 0]);
    assert_eq!(var(&m, 0, 0), 1);
}

#[test]
fn none_physics_respects_explicit_gravity_velmul_and_turn() {
    let f = Fixture::new(
        r#"
[Movement]
yaccel=1.5
[Statedef 0]
type=A
physics=N
anim=0
ctrl=0
velset=2,-1
[State 0, acceleration]
type=Gravity
trigger1=time=0
[State 0, multiply]
type=VelMul
trigger1=time=0
x=2
[State 0, reverse]
type=Turn
trigger1=time=1
"#,
        "",
    );
    let (mut m, mut c) = f.build();
    tick(&mut m, &mut c, [0, 0]);
    assert_eq!(m.actors[0].velocity, [4., 0.5]);
    assert_eq!(m.actors[0].position, [-16., 0.5]);
    tick(&mut m, &mut c, [0, 0]);
    assert_eq!(m.actors[0].facing, -1);
    assert_eq!(m.actors[0].velocity, [-4., 0.5]);
    assert_eq!(m.actors[0].position, [-12., 1.]);
    assert_eq!(m.stats[0].landings, 0);
}

#[test]
fn grounded_push_preserves_order_redistributes_at_wall_and_respects_opt_out() {
    let f = Fixture::new(
        r#"
[Size]
ground.front=10
ground.back=5
[Statedef 0]
type=S
physics=N
anim=0
ctrl=0
[State 0, opt out]
type=PlayerPush
trigger1=time=1
value=0
"#,
        "",
    );
    let (mut m, mut c) = f.build();
    m.set_stage_bounds((-30., 30.));
    m.actors[0].position[0] = -25.;
    m.actors[1].position[0] = -10.;
    m.actors[0].velocity[0] = 10.;
    m.actors[1].velocity[0] = 30.;
    tick(&mut m, &mut c, [0, 0]);
    assert_eq!(m.stage_position(0).0, -30.);
    assert_eq!(m.stage_position(1).0, -10.);
    assert_eq!(m.stats[0].push_ticks, 1);
    m.actors[0].velocity[0] = 20.;
    m.actors[1].velocity[0] = 0.;
    tick(&mut m, &mut c, [0, 0]);
    assert_eq!(m.stage_position(0).0, m.stage_position(1).0);
    assert!(!m.actors[0].push);
}

#[test]
fn body_distance_and_boxes_use_actor_localcoord_and_facing() {
    let f = Fixture::new(
        r#"
[Size]
ground.front=10
ground.back=5
xscale=2
yscale=0.5
[Statedef 0]
anim=0
ctrl=0
physics=N
[State 0, distance]
type=VarSet
trigger1=1
fv=0
value=p2bodydist x
"#,
        "",
    );
    let air = "[Begin Action 0]\nClsn1Default: 1\nClsn1[0]=0,-20,20,0\nClsn2Default: 1\nClsn2[0]=-5,-20,5,0\n0,0,9,8,-1";
    let (mut m, mut c) = f.build_with(air, [1., 2.]);
    tick(&mut m, &mut c, [0, 0]);
    assert_eq!(
        m.actors[0].vars.read("fvar", 0).unwrap().number().unwrap(),
        10.
    );
    assert_eq!(
        m.actors[1].vars.read("fvar", 0).unwrap().number().unwrap(),
        5.
    );
    let a = m.collision_boxes(0, true).next().unwrap();
    assert_eq!((a.left, a.top, a.right, a.bottom), (-20., -10., 20., 0.));
    let b = m.collision_boxes(1, true).next().unwrap();
    assert_eq!((b.left, b.top, b.right, b.bottom), (-60., -20., 20., 0.));
    assert!(m.attack_overlap(0));
    assert!(m.attack_overlap(1));
    assert_eq!(m.actors[0].life, 1000);
    assert_eq!(m.actors[1].life, 1000);
}

#[test]
fn missing_command_input_is_neutral_and_not_a_runtime_error() {
    let f = Fixture::new(
        "[Statedef 0]\nanim=0\nctrl=1\n[State 0, neutral]\ntype=VarAdd\ntrigger1=command != \"tap\"\nv=0\nvalue=1",
        "",
    );
    let (mut m, _) = f.build();
    m.advance([None, None]);
    assert_eq!(m.stats[0].errors, 0);
    assert_eq!(var(&m, 0, 0), 1);
}
