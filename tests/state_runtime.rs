mod support;
use custom_engine::{
    catalog::Def,
    command::{CommandBank, CommandState, InputFrame, button_bit},
    expression::Value,
    expression_import::CompiledTriggers,
    round_runtime::{RoundPhase, RoundTiming},
    scene::animations,
    script::CharacterScripts,
    state_runtime::{LiveMatch, RuntimeProgram},
};
use std::{fs, path::PathBuf, sync::Arc};
struct Fixture(PathBuf);
impl Fixture {
    fn new(cns: &str, common: &str) -> Self {
        let root = support::reserve_temp("ce-state");
        fs::write(
            root.join("test.def"),
            "[Info]\nname=Fixture\nauthor=Test Author\n[Files]\ncns=test.cns\nst=test.cns\ncmd=test.cmd\nstcommon=common.cns",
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
fn authored_multitick_start_global_intro_and_control_delay() {
    let f = Fixture::new(
        r#"
[Statedef -2]
[State -2, record round]
type=VarSet
trigger1=1
v=10
value=RoundState
[Statedef 5900]
ctrl=0
anim=0
[State 5900, config]
type=VarSet
trigger1=Time=2
v=1
value=PalNo
[State 5900, exit]
type=ChangeState
trigger1=Time=2
value=5901
[Statedef 5901]
[State 5901, start]
type=ChangeState
trigger1=Time=0
value=190
[Statedef 190]
anim=190
ctrl=0
[State 190, intro]
type=AssertSpecial
trigger1=Time<8+(TeamSide-1)*4
flag=intro
[State 190, offset]
type=PosAdd
trigger1=Time=0
x=5
[State 190, exit]
type=ChangeState
trigger1=Time>=8+(TeamSide-1)*4
value=0
[Statedef 0]
anim=0
velset=0,0
[Statedef 200]
anim=200
ctrl=0
"#,
        "",
    );
    let (lab, mut c) = f.build_with(
        "[Begin Action 0]\n0,0,0,0,2\n[Begin Action 190]\n0,0,0,0,10\n[Begin Action 200]\n0,0,0,0,10",
        [1., 1.],
    );
    let make = || {
        LiveMatch::new_round(
            lab.programs.clone(),
            [(-90., 0.), (90., 0.)],
            [1, -1],
            [1., 1.],
            [0, 0],
            [1, 7],
            RoundTiming {
                start_wait: 4,
                intro_wait: 3,
                control_wait: 2,
            },
        )
    };
    let mut m = make();
    assert_eq!([m.actors[0].state, m.actors[1].state], [5900, 5900]);
    assert!(!m.actors[0].ctrl && !m.actors[1].ctrl);
    let mut trace = Vec::new();
    for t in 0..20 {
        tick(&mut m, &mut c, [0, 0]);
        trace.push(m.round_phase());
        assert_eq!(var(&m, 0, 10), m.round_phase().state());
        assert_eq!(var(&m, 1, 10), m.round_phase().state());
        assert_eq!(m.actors[0].ctrl, t >= 19);
        assert_eq!(m.actors[1].ctrl, t >= 19);
        if t == 1 {
            assert_eq!(m.actors[0].state, 5900);
            assert_eq!(var(&m, 0, 1), 0);
        }
        if t == 2 {
            assert_eq!([m.actors[0].state, m.actors[1].state], [190, 190]);
            assert_eq!([var(&m, 0, 1), var(&m, 1, 1)], [1, 7]);
            assert_eq!(m.actors[0].position[0], -85.);
        }
        if t == 10 {
            assert_eq!([m.actors[0].state, m.actors[1].state], [0, 190]);
            assert_eq!(m.round_phase(), RoundPhase::Intro);
        }
        if t == 17 {
            assert_eq!(m.round_phase(), RoundPhase::ControlDelay);
            assert_eq!(m.actors[0].position[0], -90.);
            assert_eq!(m.actors[1].position[0], 90.);
        }
    }
    assert_eq!(trace[..4], [RoundPhase::PreIntro; 4]);
    assert_eq!(trace[4..17], [RoundPhase::Intro; 13]);
    assert_eq!(trace[17..19], [RoundPhase::ControlDelay; 2]);
    assert_eq!(trace[19], RoundPhase::Active);
    assert_eq!([m.stats[0].errors, m.stats[1].errors], [0, 0]);
    tick(&mut m, &mut c, [button_bit('a'), 0]);
    assert_eq!(m.actors[0].state, 200);
    let mut reset = make();
    for (i, expected) in trace.into_iter().enumerate() {
        reset.advance([None, None]);
        assert_eq!(reset.round_phase(), expected, "reset tick {i}");
    }
    assert_eq!([var(&reset, 0, 1), var(&reset, 1, 1)], [1, 7]);
}

#[test]
fn round_timing_defaults_bounds_and_zero_wait_still_execute_config() {
    let parsed = RoundTiming::from_def(&Def::parse(
        "[Round]\nstart.waittime=-2\nintro.time=999999\nctrl.time=bad",
    ));
    assert_eq!(parsed.start_wait, 0);
    assert_eq!(parsed.intro_wait, 36000);
    assert_eq!(parsed.control_wait, RoundTiming::default().control_wait);
    let f = Fixture::new(
        "[Statedef 5900]\nanim=0\n[State 5900, config]\ntype=VarSet\ntrigger1=Time=0\nv=1\nvalue=9\n[Statedef 0]\nanim=0",
        "",
    );
    let (lab, _) = f.build();
    let mut m = LiveMatch::new_round(
        lab.programs,
        [(-40., 0.), (40., 0.)],
        [1, -1],
        [1., 1.],
        [0, 0],
        [1, 1],
        RoundTiming {
            start_wait: 0,
            intro_wait: 0,
            control_wait: 0,
        },
    );
    m.advance([None, None]);
    assert_eq!(var(&m, 0, 1), 9);
    assert_eq!(m.round_phase(), RoundPhase::PreIntro);
    m.advance([None, None]);
    assert_eq!(m.round_phase(), RoundPhase::Active);
    assert!(m.actors[0].ctrl);
    assert_eq!(m.actors[0].state, 0);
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
fn loop_start_does_not_retrigger_launch_velocity() {
    let f = Fixture::new(
        r#"
[Statedef 0]
anim=0
ctrl=1
physics=S
[Statedef 200]
anim=200
ctrl=0
physics=N
[State 200, launch]
type=VelSet
trigger1=AnimElem=2, = 0
y=-4
[State 200, count launches]
type=VarAdd
trigger1=AnimElemTime(2)=0
v=0
value=1
[State 200, gravity]
type=VelAdd
trigger1=AnimElem=2, >= 0
y=1
[State 200, end of loop]
type=VarAdd
trigger1=AnimTime=0
v=1
value=1
[State 200, land]
type=ChangeState
trigger1=Vel Y>0 && Pos Y>=0
value=201
[Statedef 201]
anim=201
ctrl=0
physics=N
velset=0,0
[State 201, floor]
type=PosSet
trigger1=Time=0
y=0
[State 201, idle]
type=ChangeState
trigger1=AnimTime=0
value=0
"#,
        "",
    );
    let (mut m, mut c) = f.build_with(
        "[Begin Action 0]\n0,0,0,0,2\n[Begin Action 200]\n0,0,0,0,2\nLoopStart\n0,1,0,0,2\n[Begin Action 201]\n0,0,0,0,3",
        [1., 1.],
    );
    tick(&mut m, &mut c, [button_bit('a'), 0]);
    for _ in 0..45 {
        tick(&mut m, &mut c, [0, 0]);
        assert!(m.actors[0].position[1] >= -6.);
    }
    assert_eq!(var(&m, 0, 0), 1, "launch should happen only once");
    assert!(var(&m, 0, 1) > 0, "end of loop must remain observable");
    assert_eq!(
        (m.actors[0].state, m.actors[0].position[1], m.actors[0].ctrl),
        (0, 0., true)
    );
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
fn positive_transition_stops_old_state_and_new_time_zero_runs_same_tick() {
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
    assert_eq!(m.actors[0].time, 1);
    assert_eq!(var(&m, 0, 0), 2);
    tick(&mut m, &mut c, [0, 0]);
    assert_eq!(m.actors[0].render_elapsed(), 2);
    assert_eq!(m.actors[0].anim_elapsed, 3);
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
    // next tick's velocity. Landing executes authored state 52 on the crossing tick.
    tick(&mut m, &mut c, [0, 0]);
    assert_eq!(m.actors[0].state, 50);
    assert_eq!(m.actors[0].position[1], -4.);
    assert_eq!(m.actors[0].velocity[1], -2.);
    for _ in 0..4 {
        tick(&mut m, &mut c, [0, 0]);
    }
    assert_eq!(m.actors[0].state, 52);
    assert_eq!(m.actors[0].time, 1);
    assert_eq!(m.actors[0].position[1], 0.);
    assert_eq!(m.actors[0].velocity[1], 0.);
    assert_eq!(m.stats[0].landings, 1);
    assert_eq!(var(&m, 0, 0), 1);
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

fn direction_tick(m: &mut LiveMatch, c: &mut [CommandState; 2], x: i8, y: i8) {
    c[0].advance(InputFrame { x, y, buttons: 0 }, m.actors[0].facing);
    c[1].advance(InputFrame::default(), m.actors[1].facing);
    m.advance([Some(&c[0]), Some(&c[1])]);
}

#[test]
fn native_input_selects_authored_common_states_and_velocity_aliases() {
    let f = Fixture::new(
        r#"
[Velocity]
walk.fwd=2.5
walk.back=-2
jump.neu=0,-7
[Movement]
yaccel=1
[Statedef 0]
anim=0
type=S
physics=S
ctrl=1
velset=0,0
[Statedef 20]
type=S
ctrl=1
physics=N
anim=200
[State 20, forward]
type=VelSet
trigger1=1
x=const(velocity.walk.fwd.x)
[Statedef 40]
type=S
physics=N
anim=0
ctrl=0
[State 40, jump]
type=ChangeState
trigger1=time=1
value=50
[Statedef 50]
type=A
physics=A
anim=201
ctrl=0
velset=0,const(velocity.jump.y)
[Statedef 52]
type=S
physics=S
anim=0
ctrl=0
velset=0,0
[State 52, floor]
type=PosSet
trigger1=1
y=0
[State 52, end]
type=ChangeState
trigger1=time=1
value=0
[Statedef 10]
type=C
ctrl=1
physics=C
anim=0
[Statedef 12]
type=S
ctrl=1
physics=S
anim=0
[State 12, stand]
type=ChangeState
trigger1=1
value=0
"#,
        "",
    );
    let (mut m, mut c) = f.build();
    direction_tick(&mut m, &mut c, 1, 0);
    assert_eq!(m.actors[0].state, 20);
    assert_eq!(m.actors[0].velocity[0], 2.5);
    assert_eq!(m.actors[0].position[0], -17.5);
    direction_tick(&mut m, &mut c, 0, 0);
    assert_eq!(m.actors[0].state, 0);
    direction_tick(&mut m, &mut c, 0, 1);
    assert_eq!(m.actors[0].state, 10);
    direction_tick(&mut m, &mut c, 0, 0);
    assert_eq!(m.actors[0].state, 0);
    direction_tick(&mut m, &mut c, 0, -1);
    assert_eq!(m.actors[0].state, 40);
    direction_tick(&mut m, &mut c, 0, 0);
    assert_eq!(m.actors[0].state, 50);
    assert_eq!(m.actors[0].position[1], -7.);
    for _ in 0..20 {
        direction_tick(&mut m, &mut c, 0, 0);
    }
    assert_eq!(m.actors[0].state, 0);
    assert_eq!(m.actors[0].position[1], 0.);
    assert_eq!(m.stats[0].errors, 0);
    assert_eq!(m.stats[0].native_transitions, 5);
}

#[test]
fn negative_passes_survive_a_transition_and_state_entry_has_defined_precedence() {
    let f = Fixture::new(
        r#"
[Statedef -3]
[State -3, first]
type=ChangeState
trigger1=Time=0 && StateNo=0
value=200
ctrl=0
anim=201
[Statedef -2]
[State -2, observed]
type=VarAdd
trigger1=StateNo=200 && Time=0 && Anim=201 && !Ctrl
v=0
value=1
[Statedef -1]
[State -1, observed]
type=VarAdd
trigger1=StateNo=200 && Time=0
v=0
value=2
[Statedef 0]
anim=0
ctrl=1
[Statedef 200]
anim=200
ctrl=1
poweradd=100
[State 200, entry]
type=VarAdd
trigger1=Time=0 && Anim=200 && Ctrl
v=0
value=4
"#,
        "",
    );
    let (mut m, mut c) = f.build();
    tick(&mut m, &mut c, [0, 0]);
    assert_eq!(var(&m, 0, 0), 7);
    assert_eq!(m.actors[0].power, 100);
    assert_eq!(m.actors[0].anim, 200);
    assert_eq!(m.actors[0].time, 1);
}

#[test]
fn pathological_state_chain_is_bounded_and_diagnosed() {
    let f = Fixture::new(
        r#"
[Statedef 0]
anim=0
ctrl=0
[State 0, cycle]
type=ChangeState
trigger1=1
value=200
[Statedef 200]
anim=200
[State 200, cycle]
type=ChangeState
trigger1=1
value=0
"#,
        "",
    );
    let (mut m, mut c) = f.build();
    tick(&mut m, &mut c, [0, 0]);
    assert!(m.stats[0].transitions <= 64);
    assert!(m.stats[0].budget_ticks >= 1);
    assert!(!m.diagnostics.is_empty());
}

#[test]
#[ignore = "requires local authorized files supplied by CE_COMPAT_ROOT and CE_COMPAT_DEF"]
fn real_roster_locomotion() {
    let root = PathBuf::from(std::env::var_os("CE_COMPAT_ROOT").unwrap());
    let def = root.join(std::env::var_os("CE_COMPAT_DEF").unwrap());
    let manifest = Def::load(&def).unwrap();
    let air = custom_engine::catalog::resolve(
        &root,
        def.parent().unwrap(),
        manifest.get("files", "anim").unwrap(),
    )
    .unwrap();
    let scripts = CharacterScripts::load(&root, &def, &|| false).unwrap();
    let cmds = Arc::new(CommandBank::compile(&scripts, &|| false).unwrap());
    let trig = Arc::new(CompiledTriggers::compile(&scripts, &|| false).unwrap());
    let p = Arc::new(
        RuntimeProgram::build(
            &scripts,
            trig,
            animations(&Def::load(&air).unwrap()),
            &|| false,
        )
        .unwrap(),
    );
    let (mut m, mut c) = (
        LiveMatch::new(
            [p.clone(), p],
            [(-90., 0.), (90., 0.)],
            [1, -1],
            [1., 1.],
            [0, 0],
        ),
        [CommandState::new(cmds.clone()), CommandState::new(cmds)],
    );
    let mut seen = std::collections::BTreeSet::new();
    for (label, x, y, ticks) in [
        ("idle", 0, 0, 12),
        ("forward", 1, 0, 15),
        ("release", 0, 0, 15),
        ("back", -1, 0, 15),
        ("release", 0, 0, 15),
        ("crouch", 0, 1, 15),
        ("release", 0, 0, 15),
        ("jump", 0, -1, 1),
        ("air", 0, 0, 90),
    ] {
        let start_x = m.actors[0].position[0];
        let mut min_y = 0.0f64;
        for _ in 0..ticks {
            direction_tick(&mut m, &mut c, x, y);
            seen.insert(m.actors[0].state);
            min_y = min_y.min(m.actors[0].position[1]);
        }
        println!(
            "{label}: state={} anim={} dx={:.2} min_y={:.2} ctrl={} errors={}",
            m.actors[0].state,
            m.actors[0].anim,
            m.actors[0].position[0] - start_x,
            min_y,
            m.actors[0].ctrl,
            m.stats[0].errors
        );
        if label == "forward" {
            assert!(m.actors[0].position[0] > start_x + 5.);
        }
        if label == "back" {
            assert!(m.actors[0].position[0] < start_x - 5.);
        }
        if label == "air" {
            assert!(min_y < -10.);
            assert!(m.actors[0].position[1].abs() < 0.1);
        }
    }
    println!(
        "states: {seen:?}; first diagnostics: {:?}",
        m.diagnostics.iter().take(8).collect::<Vec<_>>()
    );
    assert!(seen.contains(&20) && seen.contains(&40) && seen.contains(&50));
    assert!(seen.contains(&10) || seen.contains(&11));
}

#[test]
fn two_root_identity_queries_use_manifest_and_absent_names() {
    let f = Fixture::new(
        r#"
[Statedef 0]
anim=0
ctrl=1
[State 0, real names]
type=VarAdd
trigger1=Name="fixture" && P2Name="FIXTURE" && AuthorName="test author" && TeamMode=single && NumPartner=0
v=0
value=1
[State 0, no third or fourth root]
type=VarAdd
trigger1=P3Name!="fixture" && P4Name!="fixture" && !(P4Name="")
v=0
value=2
"#,
        "",
    );
    let (mut m, mut c) = f.build();
    tick(&mut m, &mut c, [0, 0]);
    assert_eq!(var(&m, 0, 0), 3);
    assert_eq!(m.stats[0].errors, 0);
}

#[test]
fn movement_assertions_and_airjump_use_authored_state_and_rising_edge() {
    let f = Fixture::new(
        r#"
[Movement]
airjump.num=1
airjump.height=1
[Statedef 0]
type=S
physics=N
anim=0
ctrl=1
[State 0, no walk]
type=AssertSpecial
trigger1=time<3
flag=NoWalk
[Statedef 20]
anim=200
ctrl=1
[Statedef 40]
type=A
physics=N
anim=200
ctrl=1
velset=0,-2
[Statedef 45]
type=A
physics=N
anim=201
ctrl=1
[State 45, count]
type=VarAdd
trigger1=time=0
v=0
value=1
"#,
        "",
    );
    let (mut m, mut c) = f.build();
    direction_tick(&mut m, &mut c, 0, 0);
    for _ in 0..3 {
        direction_tick(&mut m, &mut c, 1, 0);
        assert_eq!(m.actors[0].state, 0);
    }
    direction_tick(&mut m, &mut c, 1, 0);
    assert_eq!(m.actors[0].state, 20);
    direction_tick(&mut m, &mut c, 0, -1);
    assert_eq!(m.actors[0].state, 40);
    direction_tick(&mut m, &mut c, 0, -1);
    assert_eq!(m.actors[0].state, 40);
    direction_tick(&mut m, &mut c, 0, 0);
    direction_tick(&mut m, &mut c, 0, -1);
    assert_eq!(m.actors[0].state, 45);
    direction_tick(&mut m, &mut c, 0, 0);
    direction_tick(&mut m, &mut c, 0, -1);
    assert_eq!(var(&m, 0, 0), 1);
    assert_eq!(m.stats[0].errors, 0);
}

#[test]
fn palette_bootstrap_and_default_movement_type_restore() {
    let f = Fixture::new(
        r#"
[Statedef 5900]
type=S
[State init]
type=VarRangeSet
trigger1=PrevStateNo != 5901 && RoundsExisted=0
fvalue=0
[State init]
type=ChangeState
trigger1=PrevStateNo != 5901
value=5901
[State init]
type=ChangeState
trigger1=PrevStateNo=5901
value=190
[Statedef 5901]
[State config]
type=VarSet
trigger1=PalNo=1 || PalNo=2
fvar(1)=1
[State config]
type=ChangeState
trigger1=1
value=5900
[Statedef 190]
[State intro]
type=VarSet
trigger1=1
v=5
value=99
[Statedef 0]
type=S
physics=S
[State idle]
type=ChangeAnim
triggerall=fvar(1)=0
trigger1=Anim!=0
value=0
[State idle]
type=ChangeAnim
triggerall=fvar(1)=1
trigger1=Anim!=1
value=1
[Statedef 200]
type=S
movetype=A
physics=N
anim=200
ctrl=0
[State attack]
type=ChangeState
trigger1=AnimTime=0
value=0
ctrl=1
"#,
        "",
    );
    let (initial, c) = f.build_with(
        "[Begin Action 0]\n0,0,0,0,3\n[Begin Action 1]\n1,0,0,0,4\n[Begin Action 200]\n2,0,0,0,3",
        [1., 1.],
    );
    let mut c = c;
    let mut m = LiveMatch::new_with_palettes(
        initial.programs,
        [(-40., 0.), (40., 0.)],
        [1, -1],
        [1., 1.],
        [0, 0],
        [1, 7],
    );
    tick(&mut m, &mut c, [0, 0]);
    assert_eq!([m.actors[0].anim, m.actors[1].anim], [1, 0]);
    assert_eq!(
        m.actors[0].vars.read("fvar", 1).unwrap().number().unwrap(),
        1.
    );
    assert_eq!(
        m.actors[1].vars.read("fvar", 1).unwrap().number().unwrap(),
        0.
    );
    assert_eq!(var(&m, 0, 5), 0); // intro not run
    tick(&mut m, &mut c, [button_bit('a'), button_bit('a')]);
    assert_eq!(m.actors[0].move_type, 'a');
    for _ in 0..10 {
        tick(&mut m, &mut c, [0, 0]);
    }
    assert_eq!([m.actors[0].state, m.actors[1].state], [0, 0]);
    assert_eq!([m.actors[0].anim, m.actors[1].anim], [1, 0]);
    assert_eq!(m.actors[0].move_type, 'i');
    assert_eq!(m.actors[0].physics, 's');
    assert_eq!(m.stats[0].errors, 0);
}

#[test]
#[ignore = "requires the locally supplied Orochi-HY files"]
fn orochi_palette_idle_and_attack_return() {
    let root = PathBuf::from(std::env::var_os("CE_COMPAT_ROOT").unwrap());
    let def = root.join(std::env::var_os("CE_COMPAT_DEF").unwrap());
    let (_, prepared) =
        custom_engine::preview_data::prepare(&root, &def, custom_engine::preview_data::Kind::Large);
    let prepared = prepared.unwrap();
    let candidates = prepared.portrait_candidates(&root, || false).unwrap();
    println!(
        "default preview candidates: {:?}",
        candidates
            .iter()
            .map(|(id, a)| (*id, a.frames.len()))
            .collect::<Vec<_>>()
    );
    assert_eq!(candidates[0].0, 1);
    assert_eq!(candidates[0].1.frames.len(), 26);
    let (mut archive, _) = prepared.open(None).unwrap();
    for frame in &candidates[0].1.frames {
        if let Some(sprite) = frame.sprite {
            let index = archive
                .find(custom_engine::sprite_file::Id(sprite.0, sprite.1))
                .unwrap();
            let decoded = archive.decode(index).unwrap();
            assert!(decoded.width > 0 && decoded.height > 0);
        }
    }
    let scripts = CharacterScripts::load(&root, &def, &|| false).unwrap();
    let cmds = Arc::new(CommandBank::compile(&scripts, &|| false).unwrap());
    let trig = Arc::new(CompiledTriggers::compile(&scripts, &|| false).unwrap());
    let p = Arc::new(
        RuntimeProgram::build(
            &scripts,
            trig,
            animations(&Def::load(prepared.air.as_ref().unwrap()).unwrap()),
            &|| false,
        )
        .unwrap(),
    );
    let mut round = LiveMatch::new_round(
        [p.clone(), p.clone()],
        [(-90., 0.), (90., 0.)],
        [1, -1],
        [1., 1.],
        [0, 0],
        [1, 7],
        RoundTiming::default(),
    );
    let mut seen_intro = [false; 2];
    for _ in 0..1800 {
        round.advance([None, None]);
        for i in 0..2 {
            seen_intro[i] |= round.actors[i].state == 191;
        }
        if round.round_phase() == RoundPhase::Active {
            break;
        }
    }
    println!(
        "Orochi first round: tick {}, phase {:?}, states {:?}, diagnostics {:?}",
        round.tick,
        round.round_phase(),
        [round.actors[0].state, round.actors[1].state],
        round.diagnostics
    );
    assert_eq!(seen_intro, [true, true]);
    assert_eq!(round.round_phase(), RoundPhase::Active);
    for i in 0..2 {
        assert_eq!(
            (
                round.actors[i].state,
                round.actors[i].anim,
                round.actors[i].ctrl
            ),
            (0, 1 - i as i32, true)
        );
    }
    for palette in [1, 4, 7, 12] {
        let mut m = LiveMatch::new_with_palettes(
            [p.clone(), p.clone()],
            [(-90., 0.), (90., 0.)],
            [1, -1],
            [1., 1.],
            [0, 0],
            [palette, palette],
        );
        let mut c = [
            CommandState::new(cmds.clone()),
            CommandState::new(cmds.clone()),
        ];
        let expected = if palette <= 6 { 1 } else { 0 };
        tick(&mut m, &mut c, [0, 0]);
        println!(
            "palette {palette}: state={} anim={} config={:?} diagnostics={:?}",
            m.actors[0].state,
            m.actors[0].anim,
            m.actors[0].vars.read("fvar", 1),
            m.diagnostics
        );
        assert_eq!((m.actors[0].state, m.actors[0].anim), (0, expected));
        for (x, y, ticks) in [
            (1, 0, 8),
            (0, 0, 20),
            (-1, 0, 8),
            (0, 0, 20),
            (0, 1, 15),
            (0, 0, 20),
            (0, -1, 1),
            (0, 0, 90),
        ] {
            for _ in 0..ticks {
                direction_tick(&mut m, &mut c, x, y);
            }
            if x == 0 && y == 0 {
                assert_eq!((m.actors[0].state, m.actors[0].anim), (0, expected));
            }
        }
        // The first back tap, release, and second back tap must exercise
        // the actual CMD double-back command for both mirrored players.
        let other_palette = if palette <= 6 {
            palette + 6
        } else {
            palette - 6
        };
        let mut dash = LiveMatch::new_with_palettes(
            [p.clone(), p.clone()],
            [(-90., 0.), (90., 0.)],
            [1, -1],
            [1., 1.],
            [0, 0],
            [palette, other_palette],
        );
        let mut dash_cmd = [
            CommandState::new(cmds.clone()),
            CommandState::new(cmds.clone()),
        ];
        for back in [true, false, true] {
            for i in 0..2 {
                dash_cmd[i].advance(
                    InputFrame {
                        x: if back { -dash.actors[i].facing } else { 0 },
                        ..Default::default()
                    },
                    dash.actors[i].facing,
                );
            }
            dash.advance([Some(&dash_cmd[0]), Some(&dash_cmd[1])]);
        }
        assert_eq!([dash.actors[0].state, dash.actors[1].state], [105, 105]);
        let mut landed = [false; 2];
        for _ in 0..120 {
            tick(&mut dash, &mut dash_cmd, [0, 0]);
            for i in 0..2 {
                landed[i] |= dash.actors[i].state == 106;
                assert!(
                    dash.actors[i].position[1] > -100.,
                    "palette {palette}: P{} drifted upwards",
                    i + 1
                );
            }
        }
        assert_eq!(landed, [true, true]);
        for (i, a) in dash.actors.iter().enumerate() {
            let idle = if i == 0 { expected } else { 1 - expected };
            assert_eq!(
                (a.state, a.anim, a.position[1], a.ctrl),
                (0, idle, 0., true)
            );
        }
        println!("palette {palette}: mirrored backdash landed and returned to idle");
        for b in ['a', 'b', 'c', 'x', 'y', 'z'] {
            tick(&mut m, &mut c, [button_bit(b), 0]);
            let started = m.actors[0].state;
            for _ in 0..180 {
                tick(&mut m, &mut c, [0, 0]);
            }
            println!(
                "palette={palette}, button={b}, start={started}, end={}/{}, ctrl={}, errors={}",
                m.actors[0].state, m.actors[0].anim, m.actors[0].ctrl, m.stats[0].errors
            );
            if m.stats[0].errors != 0 {
                println!("remaining diagnostics: {:?}", m.diagnostics);
            }
            assert_ne!(started, 0, "attack did not enter state: {b}");
            assert_eq!(
                (
                    m.actors[0].state,
                    m.actors[0].anim,
                    m.actors[0].move_type,
                    m.actors[0].ctrl
                ),
                (0, expected, 'i', true)
            );
        }
    }
}

#[test]
fn live_screen_limits_trim_only_outward_movement_in_stage_units() {
    let f = Fixture::new(
        r#"
[Statedef 0]
type=S
physics=N
anim=0
ctrl=0
"#,
        "",
    );
    let (mut m, mut c) = f.build_with("[Begin Action 0]\n0,0,0,0,-1", [2., 0.5]);
    m.set_stage_bounds((-500., 500.));
    m.set_screen_limits((-420., 420.), 100.);
    m.actors[0].velocity[0] = -4.;
    for _ in 0..30 {
        tick(&mut m, &mut c, [0, 0]);
        assert_eq!(m.stage_position(1).0, 20.);
    }
    assert_eq!(m.stage_position(0).0, -80.);
    m.actors[0].velocity[0] = 1.;
    m.actors[1].velocity[0] = 4.;
    for _ in 0..10 {
        tick(&mut m, &mut c, [0, 0]);
    }
    assert_eq!(m.stage_position(0).0, -60.);
    assert_eq!(m.stage_position(1).0, 0.);
    m.actors[0].velocity[0] = -4.;
    m.actors[1].velocity[0] = -8.;
    for _ in 0..10 {
        tick(&mut m, &mut c, [0, 0]);
    }
    let a = m.stage_position(0).0;
    let b = m.stage_position(1).0;
    assert!((b - a - 100.).abs() < 0.001);
    assert!((a - -86.666_664).abs() < 0.001);
    assert!((b - 13.333_333).abs() < 0.001);
}

#[test]
fn screenbound_move_camera_flags_are_independent_and_reset_each_tick() {
    let f = Fixture::new(
        r#"
[Statedef 0]
type=S
physics=N
anim=0
ctrl=0
[State 0, camera]
type=ScreenBound
trigger1=Time=0
value=0
movecamera=ifelse(1,0,1),1
[State 0, default flags]
type=ScreenBound
trigger1=Time=2
"#,
        "",
    );
    let (mut m, mut c) = f.build();
    m.set_stage_bounds((-500., 500.));
    m.set_screen_limits((-100., 100.), 100.);
    m.actors[0].velocity[0] = -100.;
    tick(&mut m, &mut c, [0, 0]);
    assert!(!m.actors[0].screen_bound);
    assert_eq!(m.actors[0].move_camera, [false, true]);
    assert_eq!(m.stage_position(0).0, -120.);
    m.actors[0].velocity[0] = 0.;
    tick(&mut m, &mut c, [0, 0]);
    assert!(m.actors[0].screen_bound);
    assert_eq!(m.actors[0].move_camera, [true, true]);
    assert_eq!(m.stage_position(0).0, -100.);
    tick(&mut m, &mut c, [0, 0]);
    assert!(!m.actors[0].screen_bound);
    assert_eq!(m.actors[0].move_camera, [false, false]);
    assert_eq!(m.stats[0].errors, 0);
}

#[test]
#[ignore = "requires local authorized Infernox and Orochi files"]
fn local_mixed_round_camera_regression() {
    let root = PathBuf::from(std::env::var_os("CE_COMPAT_ROOT").unwrap());
    let load = |relative: &str| {
        let def = root.join(relative);
        let manifest = Def::load(&def).unwrap();
        let air = custom_engine::catalog::resolve(
            &root,
            def.parent().unwrap(),
            manifest.get("files", "anim").unwrap(),
        )
        .unwrap();
        let scripts = CharacterScripts::load(&root, &def, &|| false).unwrap();
        let commands = Arc::new(CommandBank::compile(&scripts, &|| false).unwrap());
        let triggers = Arc::new(CompiledTriggers::compile(&scripts, &|| false).unwrap());
        let programs = Arc::new(
            RuntimeProgram::build(
                &scripts,
                triggers,
                animations(&Def::load(&air).unwrap()),
                &|| false,
            )
            .unwrap(),
        );
        (programs, CommandState::new(commands))
    };
    let (p, c1) = load("chars/Infernox-CKOFM/Infernox-CKOFM.def");
    let (q, c2) = load("chars/orochi_release-ver/orochi_release-ver.def");
    let mut m = LiveMatch::new_round(
        [p, q],
        [(-70., 0.), (70., 0.)],
        [1, -1],
        [1., 1.],
        [0, 1],
        [1, 1],
        RoundTiming::default(),
    );
    let mut c = [c1, c2];
    m.set_stage_bounds((-500., 500.));
    m.set_screen_limits((-300., 300.), 280.);
    let mut previous = (
        m.round_phase(),
        [m.actors[0].state, m.actors[1].state],
        [m.actors[0].anim, m.actors[1].anim],
    );
    for _ in 0..1800 {
        tick(&mut m, &mut c, [0, 0]);
        let now = (
            m.round_phase(),
            [m.actors[0].state, m.actors[1].state],
            [m.actors[0].anim, m.actors[1].anim],
        );
        if now != previous {
            println!(
                "tick {} {:?} positions {:?} ctrl {:?}",
                m.tick,
                now,
                [m.stage_position(0), m.stage_position(1)],
                [m.actors[0].ctrl, m.actors[1].ctrl]
            );
            previous = now;
        }
        if m.round_phase() == RoundPhase::Active && m.round_phase_ticks() > 140 {
            break;
        }
    }
    println!("mixed diagnostics: {:?}", m.diagnostics);
    assert_eq!(m.round_phase(), RoundPhase::Active);
    assert_eq!([m.actors[0].state, m.actors[1].state], [0, 0]);
    assert_eq!([m.actors[0].anim, m.actors[1].anim], [0, 1]);
    assert!(m.stats[0].idle_recoveries > 0);
    println!(
        "idle after round: {:?} {:?}",
        previous,
        [m.stage_position(0), m.stage_position(1)]
    );
    for (x, y, n) in [
        (-1, 0, 30),
        (0, 0, 40),
        (1, 0, 15),
        (0, 0, 40),
        (0, -1, 1),
        (0, 0, 120),
        (-1, 0, 1),
        (0, 0, 1),
        (-1, 0, 1),
        (0, 0, 100),
    ] {
        for _ in 0..n {
            direction_tick(&mut m, &mut c, x, y);
        }
        if x == 0 && y == 0 && n >= 40 {
            assert_eq!((m.actors[0].state, m.actors[0].anim), (0, 0));
        }
        println!(
            "direction {x},{y} after {n}: state {} anim {} pos {:?} ctrl {}",
            m.actors[0].state,
            m.actors[0].anim,
            m.stage_position(0),
            m.actors[0].ctrl
        );
    }
}

#[test]
fn missing_helper_idle_recovery_does_not_forge_guard_or_override_script_choice() {
    let f = Fixture::new(
        r#"
[Statedef 0]
type=S
physics=N
ctrl=1
[State 0, helper-gated idle]
type=ChangeAnim
trigger1=Helper(824),var(1)=0
trigger1=Anim!=0
value=0
[State 0, permitted explicit idle choice]
type=ChangeAnim
trigger1=var(1)=1
trigger1=Anim!=201
value=201
[State 0, unrelated guard]
type=VarAdd
trigger1=Helper(824),var(1)=0
v=2
value=1
[Statedef 200]
anim=200
ctrl=0
[State 200, return]
type=ChangeState
trigger1=Time=2
value=0
ctrl=1
"#,
        "",
    );
    let (mut m, mut c) = f.build();
    m.actors[1].vars.write("var", 1, Value::Int(1)).unwrap();
    tick(&mut m, &mut c, [button_bit('a'); 2]);
    for _ in 0..12 {
        tick(&mut m, &mut c, [0, 0]);
    }
    assert_eq!([m.actors[0].state, m.actors[1].state], [0, 0]);
    assert_eq!([m.actors[0].anim, m.actors[1].anim], [0, 201]);
    assert_eq!(
        [m.stats[0].idle_recoveries, m.stats[1].idle_recoveries],
        [1, 0]
    );
    assert_eq!(var(&m, 0, 2), 0);
    assert_eq!(var(&m, 1, 2), 0);
    assert!(
        m.diagnostics
            .iter()
            .any(|x| x.contains("Unavailable live redirection: helper"))
    );
}

#[test]
fn explicitly_retained_animation_is_not_replaced_by_idle_recovery() {
    let f = Fixture::new(
        r#"
[Statedef 0]
type=S
anim=-1
ctrl=1
[State 0, helper-gated idle]
type=ChangeAnim
trigger1=Helper(1),var(0)=0
value=0
[Statedef 200]
anim=200
ctrl=0
[State 200, return]
type=ChangeState
trigger1=Time=2
value=0
ctrl=1
"#,
        "",
    );
    let (mut m, mut c) = f.build();
    tick(&mut m, &mut c, [button_bit('a'); 2]);
    for _ in 0..10 {
        tick(&mut m, &mut c, [0, 0]);
    }
    assert_eq!((m.actors[0].state, m.actors[0].anim), (0, 200));
    assert_eq!(m.stats[0].idle_recoveries, 0);
}

#[test]
fn action_prefetch_uses_compiled_state_and_controller_result_branches() {
    let f = Fixture::new(
        r#"
[Statedef 0]
anim=0
ctrl=1
[Statedef 200]
anim=ifelse(P2Dist X>35, 201, 200)
[State 200, alternative]
type=ChangeAnim
trigger1=1
value=cond(var(1), 9876, ifelse(var(2), 9877, 9878))
[State 200, next]
type=ChangeState
trigger1=0
value=1000
anim=9879
[State 200, dynamic]
type=ChangeAnim
trigger1=0
value=var(12)
[Statedef 1000]
anim=1000
"#,
        "",
    );
    let mut air = String::new();
    for id in [0, 12, 35, 200, 201, 9876, 9877, 9878, 9879, 1000] {
        air.push_str(&format!("[Begin Action {id}]\n0,0,0,0,1\n"));
    }
    for id in 2000..2120 {
        air.push_str(&format!("[Begin Action {id}]\n0,0,0,0,1\n"));
    }
    let (m, _) = f.build_with(&air, [1., 1.]);
    let plan = m.programs[0].action_ids().collect::<Vec<_>>();
    for id in [200, 201, 9876, 9877, 9878, 9879] {
        assert!(
            plan.iter().position(|&x| x == id).unwrap()
                < plan.iter().position(|&x| x == 1000).unwrap()
        );
    }
    assert_eq!(plan.iter().filter(|&&x| x == 201).count(), 1);
    assert!(
        plan.iter().position(|&x| x == 35).unwrap() > plan.iter().position(|&x| x == 1000).unwrap()
    );
}

fn roster_pair(relative: &str) -> (LiveMatch, [CommandState; 2]) {
    let root = PathBuf::from(std::env::var_os("CE_COMPAT_ROOT").unwrap());
    let def = root.join(relative);
    let manifest = Def::load(&def).unwrap();
    let air = custom_engine::catalog::resolve(
        &root,
        def.parent().unwrap(),
        manifest.get("files", "anim").unwrap(),
    )
    .unwrap();
    let scripts = CharacterScripts::load(&root, &def, &|| false).unwrap();
    let cmds = Arc::new(CommandBank::compile(&scripts, &|| false).unwrap());
    let trig = Arc::new(CompiledTriggers::compile(&scripts, &|| false).unwrap());
    let p = Arc::new(
        RuntimeProgram::build(
            &scripts,
            trig,
            animations(&Def::load(&air).unwrap()),
            &|| false,
        )
        .unwrap(),
    );
    (
        LiveMatch::new(
            [p.clone(), p],
            [(-200., 0.), (200., 0.)],
            [1, -1],
            [1., 1.],
            [0, 0],
        ),
        [CommandState::new(cmds.clone()), CommandState::new(cmds)],
    )
}

fn player_input(m: &mut LiveMatch, c: &mut [CommandState; 2], x: i8, y: i8, buttons: u16) {
    c[0].advance(InputFrame { x, y, buttons }, m.actors[0].facing);
    c[1].advance(InputFrame::default(), m.actors[1].facing);
    m.advance([Some(&c[0]), Some(&c[1])]);
}

#[test]
#[ignore = "requires local authorized Testament-HY files"]
fn testament_directional_dodge_keeps_first_velocity() {
    for (direction, state) in [(1, 700), (-1, 710), (0, 720)] {
        let (mut m, mut c) = roster_pair("chars/Testament-HY/kfm.def");
        for _ in 0..8 {
            player_input(&mut m, &mut c, 0, 0, 0);
        }
        let x = m.actors[0].position[0];
        player_input(&mut m, &mut c, direction, 0, button_bit('z'));
        let a = &m.actors[0];
        println!(
            "dodge direction={direction}, state={}, velocity={:?}, displacement={}",
            a.state,
            a.velocity,
            a.position[0] - x
        );
        assert_eq!(a.state, state);
        assert_eq!(a.anim, state);
        assert!((a.position[0] - x - 20. * f64::from(direction)).abs() < 0.001);
        for _ in 0..100 {
            player_input(&mut m, &mut c, 0, 0, 0);
        }
        assert_eq!(m.actors[0].state, 0);
        assert!(m.actors[0].ctrl);
    }
}

#[test]
#[ignore = "requires local authorized Momoko_KOF files"]
fn momoko_short_hop_and_full_jump_keep_authored_trajectories() {
    for (held, expected_launch, expected_second, expected_anim) in
        [(1, -7., -6.56, 51), (4, -8.4, -7.96, 41)]
    {
        let (mut m, mut c) = roster_pair("chars/Momoko_KOF/Momoko_KOF.def");
        for _ in 0..8 {
            player_input(&mut m, &mut c, 0, 0, 0);
        }
        let mut samples = Vec::new();
        let mut min_y = 0f64;
        for t in 0..100 {
            player_input(&mut m, &mut c, 0, if t < held { -1 } else { 0 }, 0);
            let a = &m.actors[0];
            if t < 9 {
                println!(
                    "held={held} t={t} st={} at={} anim={} y={:.3} vy={:.3} hold={} vars=({}, {})",
                    a.state,
                    a.time,
                    a.anim,
                    a.position[1],
                    a.velocity[1],
                    c[0].active("holdup"),
                    var(&m, 0, 13),
                    var(&m, 0, 16)
                );
            }
            if a.state == 50 {
                samples.push((a.position[1], a.velocity[1], a.anim));
                min_y = min_y.min(a.position[1]);
            }
        }
        println!("held={held} samples={} peak={min_y}", samples.len());
        assert!(samples.len() >= 2);
        // This character also writes var(16) in -2, after -3; retain the
        // authored overwrite instead of adding an extra gravity impulse.
        assert_eq!(samples[0].2, expected_anim);
        assert!((samples[0].0 - expected_launch).abs() < 0.001);
        assert!((samples[1].1 - (expected_second + 0.44)).abs() < 0.001);
        assert!((min_y - if held == 1 { -59.2 } else { -84.4 }).abs() < 0.001);
        assert_eq!(samples.len(), if held == 1 { 32 } else { 39 });
        assert_eq!(m.actors[0].state, 0);
        assert_eq!(m.actors[0].position[1], 0.);
    }
}

#[test]
fn first_scalar_parameter_wins_without_dropping_repeated_triggers() {
    let f = Fixture::new(
        r#"
[Statedef 0]
anim=0
ctrl=1
physics=N
[Statedef 200]
anim=200
ctrl=0
physics=N
velset=4,0
VeLsEt=0,0
[State 200, skip if second condition is false]
type=VelSet
trigger1=1
trigger1=0
x=99
[State 200, first value]
type=VarSet
trigger1=Time=0
v=0
value=7
value=0
"#,
        "",
    );
    let (mut m, mut c) = f.build();
    let x = m.actors[0].position[0];
    tick(&mut m, &mut c, [button_bit('a'), 0]);
    assert_eq!(m.actors[0].state, 200);
    assert_eq!(m.actors[0].position[0], x + 4.);
    assert_eq!(var(&m, 0, 0), 7);
}

const COMBAT_AIR: &str = r#"
[Begin Action 0]
Clsn2Default: 1
Clsn2[0] = -12,-35,12,0
0,0,0,0,-1
[Begin Action 200]
Clsn1Default: 1
Clsn1[0] = 0,-30,55,-2
Clsn2Default: 1
Clsn2[0] = -12,-35,12,0
0,0,0,0,12
[Begin Action 5000]
Clsn2Default: 1
Clsn2[0] = -12,-35,12,0
0,0,0,0,-1
"#;
const COMBAT_CNS: &str = r#"
[Statedef 0]
type=S
movetype=I
physics=N
anim=0
ctrl=1
[Statedef 200]
type=S
movetype=A
physics=N
anim=200
ctrl=0
[State 200, strike]
type=HitDef
trigger1=time=0
attr=S,NA
damage=100,0
pausetime=3,4
ground.velocity=-2
ground.hittime=5
ground.slidetime=4
getpower=75
givepower=25
[State 200, confirmed]
type=VarSet
trigger1=MoveHit=1
v=1
value=1
[State 200, finish]
type=ChangeState
trigger1=AnimTime=0
value=0
ctrl=1
"#;
const COMBAT_COMMON: &str = r#"
[Statedef 5000]
type=S
movetype=H
physics=N
anim=5000
ctrl=0
[State 5000, reaction data]
type=VarSet
trigger1=time=0
v=2
value=GetHitVar(damage)
[State 5000, recoil]
type=HitVelSet
trigger1=HitShakeOver
persistent=0
x=1
y=1
[State 5000, recover]
type=ChangeState
trigger1=HitOver
value=0
ctrl=1
"#;

#[test]
fn direct_hit_uses_authored_boxes_reaction_and_independent_hitpause() {
    let f = Fixture::new(COMBAT_CNS, COMBAT_COMMON);
    let (mut m, mut c) = f.build_with(COMBAT_AIR, [1., 1.]);
    m.set_combat(true);
    tick(&mut m, &mut c, [button_bit('a'), 0]);
    assert_eq!(m.actors[1].life, 900);
    assert_eq!(m.actors[1].state, 5000);
    assert_eq!(m.actors[0].combat.pause, 3);
    assert_eq!(m.actors[1].combat.incoming.shake, 4);
    assert_eq!(m.actors[0].power, 75);
    assert_eq!(m.actors[1].power, 25);
    let t = m.actors[0].time;
    let anim = m.actors[0].anim_elapsed;
    for _ in 0..3 {
        tick(&mut m, &mut c, [0, 0]);
        assert_eq!(m.actors[0].time, t);
        assert_eq!(m.actors[0].anim_elapsed, anim);
        assert_eq!(m.actors[1].life, 900);
    }
    assert_eq!(var(&m, 1, 2), 100);
    tick(&mut m, &mut c, [0, 0]);
    assert_eq!(var(&m, 0, 1), 1);
    for _ in 0..20 {
        tick(&mut m, &mut c, [0, 0]);
    }
    assert_eq!(m.actors[1].life, 900);
    assert_eq!(m.actors[1].state, 0);
    assert_eq!(m.stats[0].hits, 1);
    assert!(m.actors[1].position[0] > 20.);
    assert_eq!(
        [m.stats[0].errors, m.stats[1].errors],
        [0, 0],
        "{:?}",
        m.diagnostics
    );
}

#[test]
fn collision_only_disabled_whiff_and_invulnerability_do_not_damage() {
    let f = Fixture::new(COMBAT_CNS, COMBAT_COMMON);
    let (mut m, mut c) = f.build_with(COMBAT_AIR, [1., 1.]);
    tick(&mut m, &mut c, [button_bit('a'), 0]);
    assert!(m.attack_overlap(0));
    assert_eq!(m.actors[1].life, 1000);
    let (mut m, mut c) = f.build_with(COMBAT_AIR, [1., 1.]);
    m.set_combat(true);
    m.actors[1].position[0] = 200.;
    tick(&mut m, &mut c, [button_bit('a'), 0]);
    assert_eq!(m.actors[1].life, 1000);
    let f = Fixture::new(
        &format!(
            "{COMBAT_CNS}\n[Statedef -2]\n[State -2, immunity]\ntype=NotHitBy\ntrigger1=TeamSide=2\nvalue=SCA\ntime=1"
        ),
        COMBAT_COMMON,
    );
    let (mut m, mut c) = f.build_with(COMBAT_AIR, [1., 1.]);
    m.set_combat(true);
    for buttons in [[button_bit('a'), 0], [0, 0], [0, 0]] {
        tick(&mut m, &mut c, buttons);
        assert!(m.attack_overlap(0));
        assert_eq!(m.actors[1].life, 1000);
    }
}

#[test]
fn simultaneous_strikes_trade_without_order_bias() {
    let f = Fixture::new(COMBAT_CNS, COMBAT_COMMON);
    let (mut m, mut c) = f.build_with(COMBAT_AIR, [1., 1.]);
    m.set_combat(true);
    tick(&mut m, &mut c, [button_bit('a'); 2]);
    for i in 0..2 {
        assert_eq!(m.actors[i].life, 900);
        assert_eq!(m.actors[i].state, 5000);
        assert_eq!(m.actors[i].combat.hits, 1);
        assert_eq!(m.actors[i].combat.incoming.shake, 4);
        assert_eq!(m.actors[i].power, 100);
        assert_eq!(m.stats[i].hits, 1);
    }
}

#[test]
#[ignore = "requires authorized local character scripts and AIR"]
fn local_direct_combat() {
    let root = PathBuf::from(std::env::var_os("CE_COMPAT_ROOT").unwrap());
    let def = root.join(std::env::var_os("CE_COMPAT_DEF").unwrap());
    let manifest = Def::load(&def).unwrap();
    let air = custom_engine::catalog::resolve(
        &root,
        def.parent().unwrap(),
        manifest.get("files", "anim").unwrap(),
    )
    .unwrap();
    let scripts = CharacterScripts::load(&root, &def, &|| false).unwrap();
    let bank = Arc::new(CommandBank::compile(&scripts, &|| false).unwrap());
    let trig = Arc::new(CompiledTriggers::compile(&scripts, &|| false).unwrap());
    let p = Arc::new(
        RuntimeProgram::build(
            &scripts,
            trig,
            animations(&Def::load(&air).unwrap()),
            &|| false,
        )
        .unwrap(),
    );
    let mut hits = 0;
    for button in ['a', 'b', 'c', 'x', 'y', 'z'] {
        let mut m = LiveMatch::new(
            [p.clone(), p.clone()],
            [(-17., 0.), (17., 0.)],
            [1, -1],
            [1., 1.],
            [0, 0],
        );
        m.set_combat(true);
        let mut c = [
            CommandState::new(bank.clone()),
            CommandState::new(bank.clone()),
        ];
        for _ in 0..10 {
            tick(&mut m, &mut c, [0, 0]);
        }
        tick(&mut m, &mut c, [button_bit(button), 0]);
        let mut states = std::collections::BTreeSet::new();
        for _ in 0..100 {
            tick(&mut m, &mut c, [0, 0]);
            states.insert(m.actors[0].state);
        }
        hits += m.stats[0].hits;
        eprintln!(
            "{button}: states {states:?}; hits={} life={}/{} target state={}",
            m.stats[0].hits, m.actors[1].life, m.actors[1].life_max, m.actors[1].state
        );
    }
    assert!(
        hits > 0,
        "no direct strike landed in this local character smoke test"
    );
}

#[test]
fn positive_damage_is_at_least_one_and_nonlethal_damage_leaves_one_hp() {
    let f = Fixture::new(
        &format!("[Data]\nlife=10\nattack=1\ndefence=1000\n{}", COMBAT_CNS),
        COMBAT_COMMON,
    );
    let (mut m, mut c) = f.build_with(COMBAT_AIR, [1., 1.]);
    m.set_combat(true);
    tick(&mut m, &mut c, [button_bit('a'), 0]);
    assert_eq!(m.actors[1].life, 9);
    let f = Fixture::new(
        &format!(
            "[Data]\nlife=10\n{}",
            COMBAT_CNS.replace("damage=100,0", "damage=100,0\nkill=0")
        ),
        COMBAT_COMMON,
    );
    let (mut m, mut c) = f.build_with(COMBAT_AIR, [1., 1.]);
    m.set_combat(true);
    tick(&mut m, &mut c, [button_bit('a'), 0]);
    assert_eq!(m.actors[1].life, 1);
}

#[test]
fn parallel_fixtures_never_share_scripts_or_paths() {
    use std::{collections::BTreeSet, sync::Barrier};
    let barrier = Arc::new(Barrier::new(16));
    let paths = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..16)
            .map(|n| {
                let barrier = barrier.clone();
                scope.spawn(move || {
                    barrier.wait();
                    let cns = format!(
                        "[Statedef 0]\n[State 0, unique]\ntype=VarSet\ntrigger1=1\nv=0\nvalue={n}"
                    );
                    let f = Fixture::new(&cns, "");
                    barrier.wait();
                    assert_eq!(fs::read_to_string(f.0.join("test.cns")).unwrap(), cns);
                    let (mut m, mut c) = f.build();
                    tick(&mut m, &mut c, [0, 0]);
                    assert_eq!(var(&m, 0, 0), n);
                    f.0.clone()
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|h| h.join().unwrap())
            .collect::<BTreeSet<_>>()
    });
    assert_eq!(paths.len(), 16);
}

// Authored common state 5110 deliberately has NO ChangeState to 5120.
// The legacy engine owns its countdown. Test the whole flight/bounce/lie/get-up
// cycle, not merely a synthetic jump from 5110 to idle.
const FALL_COMMON: &str = r#"
[Statedef 5000]
type=S
movetype=H
physics=N
anim=5000
ctrl=0
[State 5000, launch]
type=ChangeState
trigger1=HitShakeOver
value=5050
[Statedef 5050]
type=A
movetype=H
physics=N
anim=5050
[State 5050, velocity]
type=HitVelSet
trigger1=Time=0
x=1
y=1
[State 5050, gravity]
type=VelAdd
trigger1=1
y=GetHitVar(yaccel)
[State 5050, recovery info]
type=VarSet
trigger1=!!CanRecover
v=3
value=GetHitVar(fall.time)
[State 5050, ground]
type=ChangeState
trigger1=Vel Y>0 && Pos Y>=0
value=5100
[Statedef 5100]
type=L
movetype=H
physics=N
anim=5100
[State 5100, ground]
type=PosSet
trigger1=Time=0
y=0
[State 5100, impact damage]
type=HitFallDamage
trigger1=1
[State 5100, stay]
type=PosFreeze
trigger1=1
[State 5100, bounce]
type=ChangeState
trigger1=Time=2
value=5160
[Statedef 5160]
type=A
movetype=H
physics=N
anim=5160
[State 5160, velocity]
type=HitFallVel
trigger1=Time=0
[State 5160, record]
type=VarSet
trigger1=Time=0
v=4
value=floor(Vel Y)
[State 5160, gravity]
type=VelAdd
trigger1=1
y=GetHitVar(yaccel)
[State 5160, ground]
type=ChangeState
trigger1=Vel Y>0 && Pos Y>=0
value=5110
[Statedef 5110]
type=L
movetype=H
physics=N
anim=5110
velset=0,0
[State 5110, ground]
type=PosSet
trigger1=Time=0
y=0
[State 5110, count]
type=VarSet
trigger1=1
v=5
value=GetHitVar(recovertime)
[State 5110, fall count]
type=VarSet
trigger1=Time=0
v=6
value=GetHitVar(fallcount)
[Statedef 5120]
type=S
movetype=I
physics=N
anim=5120
ctrl=0
[State 5120, completed]
type=ChangeState
trigger1=AnimTime=0
value=0
ctrl=1
"#;

fn fall_fixture(extra: &str) -> Fixture {
    Fixture::new(
        &format!(
            "[Data]\nliedown.time=9\n{}\n",
            COMBAT_CNS.replace("ground.velocity=-2", &format!("ground.velocity=-2,-3\nfall=1\nfall.yvelocity=-2\nfall.damage=20\nfall.recovertime=4\nyaccel=0.5\n{extra}"))
        ),
        FALL_COMMON,
    )
}

fn fall_air() -> String {
    format!(
        "{COMBAT_AIR}\n[Begin Action 5050]\n0,0,0,0,-1\n[Begin Action 5100]\n0,0,0,0,-1\n[Begin Action 5160]\n0,0,0,0,-1\n[Begin Action 5110]\n0,0,0,0,-1\n[Begin Action 5120]\n0,0,0,0,5"
    )
}

#[test]
fn knockdown_bounce_uses_authored_getup_and_character_liedown_time() {
    let f = fall_fixture("");
    let (mut m, mut c) = f.build_with(&fall_air(), [1., 1.]);
    m.set_combat(true);
    tick(&mut m, &mut c, [button_bit('a'), 0]);
    let mut visited = Vec::new();
    let mut lying = 0;
    for _ in 0..120 {
        tick(&mut m, &mut c, [0, 0]);
        let a = &m.actors[1];
        if visited.last() != Some(&a.state) {
            visited.push(a.state);
        }
        if a.state == 5110 {
            lying += 1;
            assert!(!a.ctrl);
        }
    }
    assert_eq!(visited, [5000, 5050, 5100, 5160, 5110, 5120, 0]);
    assert_eq!(lying, 9);
    assert_eq!(m.actors[1].life, 880);
    assert!(var(&m, 1, 3) >= 4);
    assert_eq!(var(&m, 1, 4), -2);
    assert_eq!(var(&m, 1, 5), 0);
    assert_eq!(var(&m, 1, 6), 1);
    assert_eq!(m.actors[1].combat.incoming.fall_count, 0);
    assert!(!m.actors[1].combat.incoming.fall);
    assert!(m.actors[1].ctrl);
    assert_eq!(m.actors[1].position[1], 0.);
    assert_eq!(m.stats[1].errors, 0, "{:?}", m.diagnostics);
}

#[test]
fn knockdown_does_not_get_up_after_fatal_fall_and_recovery_can_be_disabled() {
    let f = fall_fixture("fall.recover=0");
    let (mut m, mut c) = f.build_with(&fall_air(), [1., 1.]);
    m.set_combat(true);
    m.actors[1].life = 110;
    tick(&mut m, &mut c, [button_bit('a'), 0]);
    for _ in 0..120 {
        tick(&mut m, &mut c, [0, 0]);
    }
    assert_eq!(m.actors[1].life, 0);
    assert_eq!(m.actors[1].state, 5110);
    assert!(!m.actors[1].ctrl);
    assert_eq!(var(&m, 1, 3), 0);
    assert_eq!(m.stats[1].errors, 0, "{:?}", m.diagnostics);
}

#[test]
fn scalar_statedef_velocity_sets_x_and_preserves_y() {
    for (value, expected) in [
        ("0", [0., -3.]),
        ("ifelse(1,2,4)", [2., -3.]),
        ("0,0", [0., 0.]),
    ] {
        let f = Fixture::new(
            &format!(
                r#"
[Statedef 0]
type=A
physics=N
anim=0
ctrl=1
[Statedef 200]
type=A
movetype=A
physics=N
anim=200
ctrl=0
velset={value}
"#
            ),
            "",
        );
        let (mut m, mut c) = f.build();
        m.actors[0].velocity = [5., -3.];
        m.actors[0].position[1] = -20.;
        tick(&mut m, &mut c, [button_bit('a'), 0]);
        assert_eq!(m.actors[0].state, 200, "{value}: {:?}", m.diagnostics);
        assert_eq!(m.actors[0].velocity, expected);
        assert_eq!(m.stats[0].errors, 0, "{:?}", m.diagnostics);
    }
}

// User-provided fixture, not bundled with the repository. Distinguish normal
// attacks from the intentional evasive roll and verify the actual common CNS
// recovery states, not a substitute state machine.
#[test]
#[ignore = "requires authorized Akuma HY DEF/CNS/CMD/AIR via CE_COMPAT_ROOT and CE_COMPAT_DEF"]
fn local_akuma_normals_and_recovery() {
    let root = PathBuf::from(std::env::var_os("CE_COMPAT_ROOT").unwrap());
    let def = root.join(std::env::var_os("CE_COMPAT_DEF").unwrap());
    let manifest = Def::load(&def).unwrap();
    let air = custom_engine::catalog::resolve(
        &root,
        def.parent().unwrap(),
        manifest.get("files", "anim").unwrap(),
    )
    .unwrap();
    let scripts = CharacterScripts::load(&root, &def, &|| false).unwrap();
    let bank = Arc::new(CommandBank::compile(&scripts, &|| false).unwrap());
    let trig = Arc::new(CompiledTriggers::compile(&scripts, &|| false).unwrap());
    let p = Arc::new(
        RuntimeProgram::build(
            &scripts,
            trig,
            animations(&Def::load(&air).unwrap()),
            &|| false,
        )
        .unwrap(),
    );
    for (button, down, expected, strike) in [
        ('x', false, 200, true),
        ('y', false, 212, true),
        ('a', false, 230, true),
        ('b', false, 240, true),
        ('c', false, 940, true),
        ('z', false, 700, false),
        ('x', true, 400, true),
        ('y', true, 410, true),
        ('a', true, 430, true),
        ('b', true, 440, true),
    ] {
        let mut m = LiveMatch::new(
            [p.clone(), p.clone()],
            [(-17., 0.), (17., 0.)],
            [1, -1],
            [1., 1.],
            [0, 0],
        );
        m.set_combat(true);
        let mut c = [
            CommandState::new(bank.clone()),
            CommandState::new(bank.clone()),
        ];
        for _ in 0..15 {
            direction_tick(&mut m, &mut c, 0, i8::from(down));
        }
        c[0].advance(
            InputFrame {
                y: i8::from(down),
                buttons: button_bit(button),
                ..Default::default()
            },
            m.actors[0].facing,
        );
        c[1].advance(InputFrame::default(), m.actors[1].facing);
        m.advance([Some(&c[0]), Some(&c[1])]);
        let mut history = vec![m.actors[0].state];
        let mut defender = vec![m.actors[1].state];
        for _ in 0..240 {
            tick(&mut m, &mut c, [0, 0]);
            if history.last() != Some(&m.actors[0].state) {
                history.push(m.actors[0].state);
            }
            if defender.last() != Some(&m.actors[1].state) {
                defender.push(m.actors[1].state);
            }
        }
        eprintln!(
            "{button} down={down}: P1 {history:?}, P2 {defender:?}, hits {}, life {}, diagnostics {:?}",
            m.stats[0].hits, m.actors[1].life, m.diagnostics
        );
        assert!(
            history.contains(&expected),
            "{button} down={down}: {history:?}"
        );
        assert_eq!(m.actors[1].state, 0, "{button}: {defender:?}");
        assert_eq!(m.actors[0].state, 0, "{button}: {history:?}");
        assert_eq!(m.stats[0].hits > 0, strike);
        assert!(
            !m.diagnostics
                .iter()
                .any(|d| d.contains("Invalid statedef velset") || d.contains("Missing constant")),
            "{:?}",
            m.diagnostics
        );
        if button == 'c' {
            assert!(defender.contains(&5110) && defender.contains(&5120));
        }
    }
}
