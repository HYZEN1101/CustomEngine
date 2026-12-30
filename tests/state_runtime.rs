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
        c[i].advance_with_pause(
            InputFrame {
                buttons: buttons[i],
                ..Default::default()
            },
            m.actors[i].facing,
            false,
            m.end_command_buffer(i),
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
[State -3, negative persistence ignored]
type=VarAdd
trigger1=1
persistent=0
v=5
value=1
[Statedef -2]
[State -2, negative persistence ignored]
type=VarAdd
trigger1=1
persistent=3
v=6
value=1
[Statedef 0]
anim=0
ctrl=1
[State 0, once]
type=VarAdd
trigger1=1
persistent=0
v=1
value=1
[State 0, every third tick]
type=VarAdd
trigger1=var(1)=1
persistent=3
v=2
value=1
[State 0, change invalid]
type=ChangeState
trigger1=1
value=999
ctrl=0
[State 0, unsupported]
type=Projectile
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
    assert_eq!(var(&m, 0, 5), 8);
    assert_eq!(var(&m, 0, 6), 8);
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
    let (mut m, mut c) = f.build_with(
        "[Begin Action 0]\nClsn2: 1\nClsn2[0]=-20,-60,20,0\n0,0,0,0,-1",
        [1., 1.],
    );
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
fn body_distance_is_signed_at_overlap_and_measures_subject_front_even_behind() {
    let f = Fixture::new(
        "[Size]\nground.front=10\nground.back=5\n[Statedef 0]\nanim=0\nctrl=0\nphysics=N\n[State 0, distance]\ntype=VarSet\ntrigger1=1\nfv=0\nvalue=p2bodydist x",
        "",
    );
    let (mut m, mut c) = f.build();
    m.actors[0].position[0] = 0.;
    m.actors[0].facing = 1;
    m.actors[1].position[0] = 8.;
    m.actors[1].facing = -1;
    tick(&mut m, &mut c, [0, 0]);
    assert_eq!(
        m.actors[0].vars.read("fvar", 0).unwrap().number().unwrap(),
        -12.
    );
    m.actors[0].position[0] = 0.;
    m.actors[0].facing = 1;
    m.actors[1].position[0] = -30.;
    m.actors[1].facing = -1;
    tick(&mut m, &mut c, [0, 0]);
    assert_eq!(
        m.actors[0].vars.read("fvar", 0).unwrap().number().unwrap(),
        -35.
    );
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
    assert_eq!(m.stats[0].idle_recoveries, 0);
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
fn missing_helper_read_uses_legacy_zero_without_fabricating_entity() {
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
        [0, 0]
    );
    assert!(var(&m, 0, 2) > 0);
    assert!(var(&m, 1, 2) > 0);
    assert_eq!(m.helpers().count(), 0);
}

#[test]
fn authored_changeanim_overrides_explicitly_retained_animation() {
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
    assert_eq!((m.actors[0].state, m.actors[0].anim), (0, 0));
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
fn hitdef_draw_priorities_apply_only_on_contact_and_support_alias() {
    for (fields, expected) in [
        ("", [1, 0]),
        ("p1sprpriority=7\np2sprpriority=-3", [7, -3]),
        ("sprpriority=4\np2sprpriority=2", [4, 2]),
        ("sprpriority=9\np1sprpriority=5", [5, 0]),
    ] {
        let source = COMBAT_CNS.replace("damage=100,0", &format!("damage=100,0\n{fields}"));
        let f = Fixture::new(&source, COMBAT_COMMON);
        for contact in [true, false] {
            let (mut m, mut c) = f.build_with(COMBAT_AIR, [1., 1.]);
            m.set_combat(true);
            m.actors[0].sprpriority = -8;
            m.actors[1].sprpriority = 8;
            if !contact {
                m.actors[1].position[0] = 200.;
            }
            tick(&mut m, &mut c, [button_bit('a'), 0]);
            let actual = [m.actors[0].sprpriority, m.actors[1].sprpriority];
            assert_eq!(actual, if contact { expected } else { [-8, 8] });
        }
    }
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
fn resolution_constant_triggers_use_authored_localcoord() {
    let f = Fixture::new(
        r#"
[Statedef 0]
anim=0
ctrl=0
[State 0, conversion]
type=VarSet
trigger1=1
fv=0
value=const240p(4)+const480p(-8)+const720p(4)
[State 0, conversion2]
type=VarSet
trigger1=1
fv=1
value=const720p(-8)
"#,
        "",
    );
    let path = f.0.join("test.def");
    let def = fs::read_to_string(&path)
        .unwrap()
        .replace("[Info]\n", "[Info]\nlocalcoord=640,480\n");
    fs::write(path, def).unwrap();
    let (mut m, mut c) = f.build();
    tick(&mut m, &mut c, [0, 0]);
    assert_eq!(
        m.actors[0].vars.read("fvar", 0).unwrap().number().unwrap(),
        2.
    );
    assert_eq!(
        m.actors[0].vars.read("fvar", 1).unwrap().number().unwrap(),
        -4.
    );
    assert_eq!(m.stats[0].errors, 0);
}

#[test]
fn selfstate_exits_authored_getup_and_returns_control() {
    let original = fall_fixture("");
    let common = fs::read_to_string(original.0.join("common.cns")).unwrap();
    // A separate regression: keep the normal authored knockdown path,
    // but use SelfState for the recovery exit as shared common CNS files do.
    let common = common.replace(
        "[State 5120, completed]\ntype=ChangeState",
        "[State 5120, completed]\ntype=SelfState",
    );
    let cns = fs::read_to_string(original.0.join("test.cns")).unwrap();
    let f = Fixture::new(&cns, &common);
    let (mut m, mut c) = f.build_with(&fall_air(), [1., 1.]);
    m.set_combat(true);
    tick(&mut m, &mut c, [button_bit('a'), 0]);
    let mut entered_getup = false;
    let mut left_getup = false;
    for _ in 0..180 {
        tick(&mut m, &mut c, [0, 0]);
        let a = &m.actors[1];
        if a.state == 5120 {
            entered_getup = true;
            assert!(!a.ctrl);
        } else if entered_getup && a.state == 0 && a.ctrl {
            left_getup = true;
            break;
        }
    }
    assert!(
        entered_getup && left_getup,
        "SelfState must restore idle and control"
    );
    assert_eq!(m.actors[1].anim, 0);
    assert_eq!(m.stats[1].errors, 0, "{:?}", m.diagnostics);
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
        let mut kick_layers = false;
        for _ in 0..240 {
            tick(&mut m, &mut c, [0, 0]);
            if expected == 240 && m.actors[0].state == 240 {
                let front = m
                    .explods()
                    .iter()
                    .any(|e| e.owner == 0 && e.action == 232 && e.priority == 10);
                let back = m
                    .explods()
                    .iter()
                    .any(|e| e.owner == 0 && e.action == 231 && e.priority == 1);
                kick_layers |= front && back && m.actors[0].sprpriority == 1;
            }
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
        if expected == 240 {
            assert!(
                kick_layers,
                "Akuma state 240 must retain its authored rear/body/front priorities"
            );
        }
        if button == 'c' {
            assert!(defender.contains(&5110) && defender.contains(&5120));
        }
    }
}

fn guard_fixture(flag: &str, extra: &str) -> Fixture {
    let cns = COMBAT_CNS.replace(
        "damage=100,0",
        &format!("damage=100,7\n{flag}\nguard.pausetime=2,3\nguard.velocity=-1\nairguard.velocity=-1,-2\nguard.hittime=4\nguard.slidetime=3\nguard.ctrltime=2\nairguard.ctrltime=3\ngetpower=75,12\ngivepower=25,8\n{extra}"),
    ).replace("getpower=75\ngivepower=25\n", "").replace(
        "[State 200, finish]",
        "[State 200, block]\ntype=VarSet\ntrigger1=MoveGuarded=1 && MoveContact=1 && !MoveHit\nv=3\nvalue=1\n[State 200, finish]",
    );
    let mut common = format!(
        r#"{COMBAT_COMMON}
[Statedef 20]
type=S
movetype=I
physics=N
ctrl=1
anim=0
[Statedef 10]
type=C
movetype=I
physics=N
ctrl=1
anim=0
[Statedef 11]
type=C
movetype=I
physics=N
ctrl=1
anim=0
[Statedef 12]
type=S
movetype=I
physics=N
ctrl=1
anim=0
[Statedef 51]
type=A
movetype=I
physics=N
ctrl=1
anim=0
[Statedef 120]
type=U
movetype=I
physics=N
ctrl=0
anim=0
[State 120, crouch]
type=StateTypeSet
trigger1=command="holddown" && StateType != A
statetype=C
[Statedef 140]
type=U
movetype=I
physics=N
ctrl=1
anim=140
"#
    );
    for (state, next, stance) in [(150, 151, 'S'), (152, 153, 'C'), (154, 155, 'A')] {
        common.push_str(&format!(
            r#"
[Statedef {state}]
type={stance}
movetype=H
physics=N
anim=0
ctrl=0
[State reaction, inspect]
type=VarSet
trigger1=Time=0
v=4
value=GetHitVar(guarded)
[State reaction, leave]
type=ChangeState
trigger1=HitShakeOver
value={next}
[Statedef {next}]
type={stance}
movetype=H
physics=N
anim=0
ctrl=0
[State push, recoil]
type=HitVelSet
trigger1=Time=0
x=1
y=1
[State push, release]
type=ChangeState
trigger1=HitOver
value=140
"#
        ));
    }
    common.push_str(
        &COMBAT_COMMON
            .replace("5000", "5010")
            .replace("type=S", "type=C")
            .replace("anim=5010", "anim=5000"),
    );
    common.push_str(
        &COMBAT_COMMON
            .replace("5000", "5020")
            .replace("type=S", "type=A")
            .replace("anim=5020", "anim=5000"),
    );
    let f = Fixture::new(&cns, &common);
    let cmd = f.0.join("test.cmd");
    let old = fs::read_to_string(&cmd).unwrap();
    fs::write(
        cmd,
        format!("[Command]\nname=\"holddown\"\ncommand=/$D\n{old}"),
    )
    .unwrap();
    f
}

fn guard_tick(m: &mut LiveMatch, c: &mut [CommandState; 2], attack: bool, x: i8, y: i8) {
    c[0].advance(
        InputFrame {
            buttons: if attack { button_bit('a') } else { 0 },
            ..Default::default()
        },
        m.actors[0].facing,
    );
    c[1].advance(
        InputFrame {
            x,
            y,
            ..Default::default()
        },
        m.actors[1].facing,
    );
    m.advance([Some(&c[0]), Some(&c[1])]);
}

#[test]
fn guard_uses_chip_reaction_pause_and_contact_without_counting_hits() {
    let f = guard_fixture("guardflag=MA", "");
    let air = format!("{COMBAT_AIR}\n[Begin Action 140]\n0,0,0,0,2");
    let (mut m, mut c) = f.build_with(&air, [1., 1.]);
    m.set_combat(true);
    guard_tick(&mut m, &mut c, true, 1, 0);
    assert_eq!(m.actors[1].state, 150, "{:?}", m.diagnostics);
    assert_eq!(m.actors[1].life, 993);
    assert_eq!(m.actors[0].combat.pause, 2);
    assert_eq!(m.actors[1].combat.incoming.shake, 3);
    assert_eq!(m.actors[1].combat.incoming.ctrl_time, 2);
    assert_eq!(m.actors[1].combat.incoming.slide, 3);
    assert_eq!(m.actors[1].combat.incoming.velocity, [-1., 0.]);
    assert_eq!(m.actors[0].power, 12);
    assert_eq!(m.actors[1].power, 8);
    assert_eq!(m.actors[0].combat.count, 0);
    assert_eq!(m.stats[0].hits, 0);
    assert_eq!(m.stats[0].blocks, 1);
    for _ in 0..35 {
        guard_tick(&mut m, &mut c, false, 0, 0);
    }
    assert_eq!(var(&m, 0, 3), 1);
    assert_eq!(var(&m, 0, 1), 0);
    assert_eq!(var(&m, 1, 4), 1);
    assert_eq!(m.actors[1].life, 993);
    assert_eq!(m.actors[1].state, 0, "{:?}", m.diagnostics);
    assert!(m.actors[1].position[0] > 20.);
    assert_eq!(
        [m.stats[0].errors, m.stats[1].errors],
        [0, 0],
        "{:?}",
        m.diagnostics
    );
}

#[test]
fn guard_flags_match_stance_and_do_not_automatically_block() {
    let air = format!("{COMBAT_AIR}\n[Begin Action 140]\n0,0,0,0,2");
    for (flags, x, y, airborne, expect) in [
        ("H", 1, 0, false, true),
        ("H", 1, 1, false, false),
        ("L", 1, 1, false, true),
        ("L", 1, 0, false, false),
        ("MA", 1, 0, true, true),
        ("M", 1, 0, true, false),
        ("", 1, 0, false, false),
        ("MA", -1, 0, false, false),
        ("MA", 0, 0, false, false),
    ] {
        let flag = if flags.is_empty() {
            String::new()
        } else {
            format!("guardflag={flags}")
        };
        let f = guard_fixture(&flag, "");
        let (mut m, mut c) = f.build_with(&air, [1., 1.]);
        m.set_combat(true);
        if airborne {
            m.actors[1].state_type = 'a';
            m.actors[1].position[1] = -10.;
        }
        guard_tick(&mut m, &mut c, true, x, y);
        assert_eq!(
            m.stats[0].blocks,
            u64::from(expect),
            "{flags} {x} {y} {airborne} states {:?}, diagnostics {:?}",
            m.actors.each_ref().map(|a| a.state),
            m.diagnostics
        );
        assert_eq!(m.stats[0].hits, u64::from(!expect));
        if expect {
            assert_eq!(
                m.actors[1].state,
                if airborne {
                    154
                } else if y > 0 {
                    152
                } else {
                    150
                }
            );
        }
        assert_eq!(m.actors[1].life, if expect { 993 } else { 900 });
    }
}

#[test]
fn nonlethal_guard_chip_preserves_one_hp() {
    let f = guard_fixture("guardflag=M", "guard.kill=0");
    let (mut m, mut c) = f.build_with(COMBAT_AIR, [1., 1.]);
    m.set_combat(true);
    m.actors[1].life = 3;
    guard_tick(&mut m, &mut c, true, 1, 0);
    assert_eq!(m.actors[1].life, 1);
    assert_eq!(m.stats[0].blocks, 1);
}

#[test]
#[ignore = "requires authorized Akuma HY DEF/CNS/CMD/AIR via CE_COMPAT_ROOT and CE_COMPAT_DEF"]
fn local_akuma_guard_and_release() {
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
    for down in [false, true] {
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
            tick(&mut m, &mut c, [0, 0]);
        }
        let life = m.actors[1].life;
        let mut history = vec![];
        for frame in 0..240 {
            c[0].advance(
                InputFrame {
                    buttons: if frame == 0 { button_bit('x') } else { 0 },
                    ..Default::default()
                },
                m.actors[0].facing,
            );
            c[1].advance(
                InputFrame {
                    x: if frame < 24 { 1 } else { 0 },
                    y: i8::from(down && frame < 24),
                    ..Default::default()
                },
                m.actors[1].facing,
            );
            m.advance([Some(&c[0]), Some(&c[1])]);
            if history.last() != Some(&m.actors[1].state) {
                history.push(m.actors[1].state);
            }
        }
        eprintln!(
            "Akuma down={down}: defender {history:?}, hits {}, blocks {}, HP {} -> {}, diagnostics {:?}",
            m.stats[0].hits, m.stats[0].blocks, life, m.actors[1].life, m.diagnostics
        );
        assert_eq!(m.stats[0].hits, 0);
        assert_eq!(m.stats[0].blocks, 1);
        assert!(history.contains(&if down { 152 } else { 150 }));
        assert_eq!(m.actors[1].state, 0);
        assert!(m.actors[1].life > life - 20);
    }
}

#[test]
fn attack_distance_changes_guard_readiness_without_touching_collision() {
    for (extra, expected) in [("", true), ("guard.dist=10", false)] {
        let f = guard_fixture("guardflag=M", extra);
        let p = f.0.join("test.cns");
        let cns = fs::read_to_string(&p).unwrap();
        fs::write(&p, format!("{cns}\n[Statedef -2]\n[State -2, proximity]\ntype=VarSet\ntrigger1=1\nv=5\nvalue=InGuardDist")).unwrap();
        let (mut m, mut c) = f.build_with(COMBAT_AIR, [1., 1.]);
        m.set_combat(true);
        m.actors[0].position[0] = -60.;
        m.actors[1].position[0] = 60.;
        guard_tick(&mut m, &mut c, true, 1, 0);
        assert_eq!(var(&m, 1, 5), i32::from(expected));
        assert_eq!(m.actors[1].state, if expected { 120 } else { 20 });
        assert_eq!(m.actors[1].life, 1000);
    }
}

#[test]
fn asserted_unguardable_and_missing_guard_reactions_do_not_swallow_hits() {
    for missing in [false, true] {
        let f = guard_fixture("guardflag=M", "");
        let cns = f.0.join("test.cns");
        let common = f.0.join("common.cns");
        if missing {
            let text = fs::read_to_string(&common)
                .unwrap()
                .replace("[Statedef 150]", "[Statedef 9150]");
            fs::write(&common, text).unwrap();
        } else {
            let text = fs::read_to_string(&cns).unwrap();
            fs::write(&cns,text.replace("[State 200, strike]","[State 200, no guard]\ntype=AssertSpecial\ntrigger1=1\nflag=unguardable\n[State 200, strike]")).unwrap();
        }
        let (mut m, mut c) = f.build_with(COMBAT_AIR, [1., 1.]);
        m.set_combat(true);
        guard_tick(&mut m, &mut c, true, 1, 0);
        assert_eq!(m.stats[0].hits, 1, "{:?}", m.diagnostics);
        assert_eq!(m.stats[0].blocks, 0);
        assert_eq!(m.actors[1].life, 900);
    }
}

#[test]
fn positive_state_persistence_freezes_during_hitpause() {
    let cns = COMBAT_CNS.replace(
        "[State 200, finish]",
        r#"
[State 200, ordinary]
type=VarAdd
trigger1=1
v=4
value=1
persistent=4
[State 200, during hitpause]
type=VarAdd
trigger1=1
v=5
value=1
persistent=2
ignorehitpause=1
[State 200, finish]"#,
    );
    let f = Fixture::new(&cns, COMBAT_COMMON);
    let (mut m, mut c) = f.build_with(COMBAT_AIR, [1., 1.]);
    m.set_combat(true);
    tick(&mut m, &mut c, [button_bit('a'), 0]);
    assert_eq!(var(&m, 0, 4), 1);
    assert_eq!(var(&m, 0, 5), 1);
    for _ in 0..3 {
        tick(&mut m, &mut c, [0, 0]);
    }
    assert_eq!(var(&m, 0, 4), 1);
    assert_eq!(var(&m, 0, 5), 2);
    for _ in 0..3 {
        tick(&mut m, &mut c, [0, 0]);
        assert_eq!(var(&m, 0, 4), 1);
    }
    tick(&mut m, &mut c, [0, 0]);
    assert_eq!(var(&m, 0, 4), 2);
}

#[test]
fn direct_hit_id_chain_and_damage_query_are_not_fabricated() {
    for (restriction, second_hits) in [
        ("chainid=42", true),
        ("chainid=41", false),
        ("nochainid=42", false),
        ("affectteam=F", false),
    ] {
        let cns = COMBAT_CNS
            .replace("damage=100,0", "damage=100,0\nid=42")
            .replace(
                "[State 200, finish]",
                &format!(
                    r#"
[State 200, follow-up]
type=HitDef
trigger1=MoveHit=1
persistent=0
attr=S,NA
id=43
damage=20,0
{restriction}
ground.hittime=5
[State 200, finish]"#
                ),
            );
        let common = COMBAT_COMMON.replace("[State 5000, recoil]", "[State 5000, id]\ntype=VarSet\ntrigger1=Time=0\nv=7\nvalue=GetHitVar(hitid)\n[State 5000, recoil]");
        let f = Fixture::new(&cns, &common);
        let (mut m, mut c) = f.build_with(COMBAT_AIR, [1., 1.]);
        m.set_combat(true);
        tick(&mut m, &mut c, [button_bit('a'), 0]);
        assert_eq!(m.actors[1].combat.incoming.id, 42);
        assert_eq!(m.actors[1].combat.incoming.damage, 100);
        tick(&mut m, &mut c, [0, 0]);
        assert_eq!(var(&m, 1, 7), 42);
        assert_eq!(m.actors[1].combat.incoming.damage, 0);
        for _ in 0..8 {
            tick(&mut m, &mut c, [0, 0]);
        }
        assert_eq!(
            m.actors[1].life,
            if second_hits { 880 } else { 900 },
            "{restriction}: {:?}",
            m.diagnostics
        );
        assert_eq!(m.stats[0].hits, if second_hits { 2 } else { 1 });
    }
}

#[test]
#[ignore = "requires local authorized King and Happy Balrog CNS/CMD/AIR and shared common CNS"]
fn local_happy_balrog_cd_against_king_recovers() {
    let root = PathBuf::from(std::env::var_os("CE_COMPAT_ROOT").expect("CE_COMPAT_ROOT"));
    let load = |relative: &str| {
        let path = root.join(relative);
        let manifest = Def::load(&path).unwrap();
        let air = custom_engine::catalog::resolve(
            &root,
            path.parent().unwrap(),
            manifest.get("files", "anim").unwrap(),
        )
        .unwrap();
        let scripts = CharacterScripts::load(&root, &path, &|| false).unwrap();
        let bank = Arc::new(CommandBank::compile(&scripts, &|| false).unwrap());
        let triggers = Arc::new(CompiledTriggers::compile(&scripts, &|| false).unwrap());
        let program = Arc::new(
            RuntimeProgram::build(
                &scripts,
                triggers,
                animations(&Def::load(&air).unwrap()),
                &|| false,
            )
            .unwrap(),
        );
        (program, bank)
    };
    let (king, king_cmd) = load("chars/King-HY/King-HY.def");
    let (balrog, balrog_cmd) = load("chars/HappyBalrog/HappyBalrog.def");
    let mut m = LiveMatch::new(
        [king, balrog],
        [(-17., 0.), (17., 0.)],
        [1, -1],
        [1., 1.],
        [0, 0],
    );
    m.set_combat(true);
    let mut c = [CommandState::new(king_cmd), CommandState::new(balrog_cmd)];
    for _ in 0..15 {
        tick(&mut m, &mut c, [0, 0]);
    }
    tick(&mut m, &mut c, [0, button_bit('c')]);
    let mut history = Vec::new();
    let mut attack = Vec::new();
    for _ in 0..300 {
        tick(&mut m, &mut c, [0, 0]);
        if history.last() != Some(&m.actors[0].state) {
            history.push(m.actors[0].state);
        }
        if attack.last() != Some(&m.actors[1].state) {
            attack.push(m.actors[1].state);
        }
    }
    eprintln!(
        "Balrog: {attack:?}; King: {history:?}; life {}; ctrl {}; diagnostics {:?}",
        m.actors[0].life, m.actors[0].ctrl, m.diagnostics
    );
    assert!(attack.contains(&300));
    assert!(m.stats[1].hits > 0);
    assert!(history.contains(&5120));
    assert_eq!(m.actors[0].state, 0);
    assert!(m.actors[0].ctrl);
    assert!(m.diagnostics.is_empty(), "{:?}", m.diagnostics);
}

#[test]
fn direct_custom_hit_uses_attacker_states_then_selfstate_returns_to_defender() {
    let attacker = Fixture::new(
        &format!(
            "{}\n{}",
            COMBAT_CNS.replace("damage=100,0", "damage=100,0\np2stateno=510"),
            r#"
[Statedef 510]
type=A
movetype=H
physics=N
ctrl=0
[State 510, foreign timeline]
type=ChangeAnim2
trigger1=Time=0
value=8501
[State 510, extra damage]
type=LifeAdd
trigger1=Time=0
value=-10
absolute=1
[State 510, prove timeline]
type=VarSet
trigger1=AnimTime=0
v=6
value=123
[State 510, next]
type=ChangeState
trigger1=AnimTime=0
value=8002
[Statedef 8002]
type=L
movetype=H
physics=N
[State 8002, return]
type=SelfState
trigger1=Time=2
value=0
ctrl=1
anim=0
"#
        ),
        COMBAT_COMMON,
    );
    let defender = Fixture::new(
        &format!(
            "{COMBAT_CNS}\n{}",
            r#"
[Statedef 510]
[State 510, wrong owner]
type=VarSet
trigger1=1
v=6
value=-1
[Statedef -3]
[State -3, must skip foreign state]
type=VarAdd
trigger1=StateNo=510
v=7
value=1
[Statedef -2]
[State -2, still runs own global state]
type=VarAdd
trigger1=StateNo=510
v=8
value=1
"#
        ),
        COMBAT_COMMON,
    );
    // Deliberately different animation IDs and timing in the two AIR files.
    let (a, [ca, _]) = attacker.build_with(
        &format!(
            "{COMBAT_AIR}\n[Begin Action 8501]\nClsn2Default: 1\nClsn2[0]=-8,-35,8,0\n42,0,0,0,4"
        ),
        [1., 1.],
    );
    let (b, [_, cb]) = defender.build_with(
        &format!("{COMBAT_AIR}\n[Begin Action 8501]\n99,0,0,0,-1"),
        [1., 1.],
    );
    let mut m = LiveMatch::new(
        [a.programs[0].clone(), b.programs[1].clone()],
        [(-20., 0.), (20., 0.)],
        [1, -1],
        [1., 1.],
        [0, 0],
    );
    let mut c = [ca, cb];
    m.set_combat(true);
    tick(&mut m, &mut c, [button_bit('a'), 0]);
    assert_eq!(m.actors[1].state, 510);
    assert_eq!(m.actors[1].state_owner, 0);
    assert_eq!(m.actors[1].life, 900);
    let (mut foreign_anim, mut followup) = (false, false);
    for _ in 0..40 {
        tick(&mut m, &mut c, [0, 0]);
        let d = &m.actors[1];
        if d.anim == 8501 {
            foreign_anim = true;
            assert_eq!(d.anim_owner, 0);
            assert_eq!(m.collision_boxes(1, false).count(), 1);
        }
        if d.state == 8002 {
            followup = true;
            assert_eq!(d.state_owner, 0);
        }
    }
    assert!(foreign_anim && followup);
    assert_eq!(m.actors[1].life, 890);
    assert_eq!(
        (
            m.actors[1].state,
            m.actors[1].state_owner,
            m.actors[1].anim_owner
        ),
        (0, 1, 1)
    );
    assert!(m.actors[1].ctrl);
    assert_eq!(var(&m, 1, 6), 123);
    assert_eq!(var(&m, 1, 7), 0);
    assert!(var(&m, 1, 8) > 0);
    assert!(m.diagnostics.is_empty(), "{:?}", m.diagnostics);
}

#[test]
#[ignore = "requires authorized Infernox and King character scripts and AIR"]
fn local_infernox_cd_custom_reaction() {
    let root = PathBuf::from(std::env::var_os("CE_COMPAT_ROOT").unwrap());
    let load = |relative: &str| {
        let path = root.join(relative);
        let manifest = Def::load(&path).unwrap();
        let air = custom_engine::catalog::resolve(
            &root,
            path.parent().unwrap(),
            manifest.get("files", "anim").unwrap(),
        )
        .unwrap();
        let scripts = CharacterScripts::load(&root, &path, &|| false).unwrap();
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
        (p, bank)
    };
    let (infernox, ic) = load("chars/Infernox-CKOFM/Infernox-CKOFM.def");
    let (king, kc) = load("chars/King-HY/King-HY.def");
    let mut m = LiveMatch::new(
        [infernox, king],
        [(-17., 0.), (17., 0.)],
        [1, -1],
        [1., 1.],
        [0, 0],
    );
    m.set_combat(true);
    let mut c = [CommandState::new(ic), CommandState::new(kc)];
    for _ in 0..15 {
        tick(&mut m, &mut c, [0, 0]);
    }
    m.drain_sound_events().for_each(drop);
    tick(&mut m, &mut c, [button_bit('c'), 0]);
    let mut sounds = m.drain_sound_events().collect::<Vec<_>>();
    let mut attack = Vec::new();
    let mut reaction = Vec::new();
    let mut anims = Vec::new();
    for _ in 0..300 {
        tick(&mut m, &mut c, [0, 0]);
        sounds.extend(m.drain_sound_events());
        let a = &m.actors[0];
        let b = &m.actors[1];
        if attack.last() != Some(&a.state) {
            attack.push(a.state);
        }
        if reaction.last() != Some(&(b.state, b.state_owner)) {
            reaction.push((b.state, b.state_owner));
        }
        if anims.last() != Some(&(b.anim, b.anim_owner)) {
            anims.push((b.anim, b.anim_owner));
        }
    }
    eprintln!(
        "Infernox {attack:?}, King {reaction:?}, animations {anims:?}, life {}, ctrl {}, diagnostics {:?}",
        m.actors[1].life, m.actors[1].ctrl, m.diagnostics
    );
    assert!(sounds.iter().any(|e| matches!(e, custom_engine::audio::SoundEvent::Play(cue) if cue.owner == 0 && !cue.common && cue.id == (900, 0))), "{sounds:?}");
    assert!(sounds.iter().any(|e| matches!(e, custom_engine::audio::SoundEvent::Play(cue) if cue.owner == 0 && !cue.common && cue.id == (0, 14))), "{sounds:?}");
    assert!(attack.contains(&500));
    assert!(m.stats[0].hits > 0);
    assert!(reaction.contains(&(510, 0)));
    assert!(reaction.contains(&(8002, 0)));
    assert!(anims.contains(&(8501, 0)));
    assert!(
        reaction
            .iter()
            .any(|&(n, owner)| owner == 1 && matches!(n, 5110 | 5111))
    );
    assert!(reaction.contains(&(5120, 1)));
    assert_eq!(m.actors[1].state, 0);
    assert!(m.actors[1].ctrl);
    assert_eq!(m.actors[1].life, m.actors[1].life_max - 20);
}

#[test]
fn custom_hit_guard_uses_defender_guard_not_foreign_state() {
    let f = guard_fixture("guardflag=MA", "p2stateno=510");
    let air = format!("{COMBAT_AIR}\n[Begin Action 140]\n0,0,0,0,2");
    let (mut m, mut c) = f.build_with(&air, [1., 1.]);
    m.set_combat(true);
    // P2's facing is -1; holding right is back.
    guard_tick(&mut m, &mut c, true, 1, 0);
    assert_eq!(m.actors[1].state, 150);
    assert_eq!(m.actors[1].state_owner, 1);
    assert_eq!(m.actors[1].life, 993);
    assert_eq!(m.stats[0].blocks, 1);
    assert_eq!(m.stats[0].hits, 0);
}

#[test]
fn custom_hit_can_explicitly_choose_defenders_own_state_program() {
    let a = Fixture::new(
        &COMBAT_CNS.replace(
            "damage=100,0",
            "damage=100,0\np2stateno=510\np2getp1state=0",
        ),
        COMBAT_COMMON,
    );
    let b = Fixture::new(
        &format!(
            "{COMBAT_CNS}\n[Statedef 510]\ntype=S\nmovetype=H\nphysics=N\n[State 510, proof]\ntype=VarSet\ntrigger1=1\nv=6\nvalue=52"
        ),
        COMBAT_COMMON,
    );
    let (a, [ca, _]) = a.build_with(COMBAT_AIR, [1., 1.]);
    let (b, [_, cb]) = b.build_with(COMBAT_AIR, [1., 1.]);
    let mut m = LiveMatch::new(
        [a.programs[0].clone(), b.programs[1].clone()],
        [(-20., 0.), (20., 0.)],
        [1, -1],
        [1., 1.],
        [0, 0],
    );
    let mut c = [ca, cb];
    m.set_combat(true);
    tick(&mut m, &mut c, [button_bit('a'), 0]);
    for _ in 0..5 {
        tick(&mut m, &mut c, [0, 0]);
    }
    assert_eq!((m.actors[1].state, m.actors[1].state_owner), (510, 1));
    assert_eq!(var(&m, 1, 6), 52);
    assert_eq!(m.stats[0].hits, 1);
}

#[test]
fn script_play_and_stop_sound_preserve_contact_and_scheduler_order() {
    use custom_engine::audio::SoundEvent;
    let cns = COMBAT_CNS
        .replace(
            "damage=100,0",
            "damage=100,0\nhitsound=S2,3\nguardsound=4,5",
        )
        .replace(
            "[State 200, strike]",
            r#"[State 200, swing]
type=PlaySnd
trigger1=time=0
value=S(1+2),4+5
channel=31
volumescale=80
freqmul=1.5
pan=10
loop=1
lowpriority=1
[State 200, stop]
type=StopSnd
trigger1=time=1
channel=31
[State 200, global stop]
type=StopSnd
trigger1=time=2
channel=-1
[State 200, strike]"#,
        );
    let f = Fixture::new(&format!("[Data]\nvolumescale=50\n{cns}"), COMBAT_COMMON);
    let (mut m, mut c) = f.build_with(COMBAT_AIR, [1., 1.]);
    m.set_combat(true);
    m.set_audio_view(0., 100.);
    tick(&mut m, &mut c, [button_bit('a'), 0]);
    let events = m.drain_sound_events().collect::<Vec<_>>();
    assert_eq!(events.len(), 2, "{events:?}");
    let SoundEvent::Play(swing) = events[0] else {
        panic!()
    };
    assert_eq!(
        (swing.owner, swing.id, swing.channel),
        (0, (3, 9), Some(31))
    );
    assert_eq!((swing.volume, swing.pan, swing.frequency), (40, -10, 1.5));
    assert!(swing.looped && swing.low_priority && !swing.common);
    let SoundEvent::Play(hit) = events[1] else {
        panic!()
    };
    assert_eq!(
        (hit.id, hit.common, hit.volume, hit.pan),
        ((2, 3), false, 50, 20)
    );
    assert_eq!(m.actors[1].life, 900);
    let mut later = Vec::new();
    for _ in 0..15 {
        tick(&mut m, &mut c, [0, 0]);
        later.extend(m.drain_sound_events());
    }
    assert_eq!(
        later,
        [
            SoundEvent::Stop {
                owner: 0,
                channel: Some(31)
            },
            SoundEvent::StopAll
        ]
    );
}

#[test]
fn guard_sound_uses_common_bank_and_does_not_play_hit_sound() {
    use custom_engine::audio::SoundEvent;
    let f = guard_fixture("guardflag=MA", "hitsound=S1,2\nguardsound=4,5");
    let air = format!("{COMBAT_AIR}\n[Begin Action 140]\n0,0,0,0,2");
    let (mut m, mut c) = f.build_with(&air, [1., 1.]);
    m.set_combat(true);
    guard_tick(&mut m, &mut c, true, 1, 0);
    let events = m.drain_sound_events().collect::<Vec<_>>();
    assert_eq!(events.len(), 1);
    let SoundEvent::Play(sound) = events[0] else {
        panic!()
    };
    assert_eq!((sound.owner, sound.common, sound.id), (0, true, (4, 5)));
    assert_eq!(m.stats[0].blocks, 1);
}

#[test]
#[ignore = "requires local authorized King HY CNS/CMD/AIR and common CNS"]
fn local_king_normals_hit_and_hard_kick_stops() {
    let root = PathBuf::from(std::env::var_os("CE_COMPAT_ROOT").expect("CE_COMPAT_ROOT"));
    let path = root.join("chars/King-HY/King-HY.def");
    let manifest = Def::load(&path).unwrap();
    let air = custom_engine::catalog::resolve(
        &root,
        path.parent().unwrap(),
        manifest.get("files", "anim").unwrap(),
    )
    .unwrap();
    let scripts = CharacterScripts::load(&root, &path, &|| false).unwrap();
    let bank = Arc::new(CommandBank::compile(&scripts, &|| false).unwrap());
    let triggers = Arc::new(CompiledTriggers::compile(&scripts, &|| false).unwrap());
    let p = Arc::new(
        RuntimeProgram::build(
            &scripts,
            triggers,
            animations(&Def::load(&air).unwrap()),
            &|| false,
        )
        .unwrap(),
    );

    let run = |button: char, distance: f32, state: i32| {
        let mut m = LiveMatch::new(
            [p.clone(), p.clone()],
            [(-distance / 2., 0.), (distance / 2., 0.)],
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
            tick(&mut m, &mut c, [0, 0]);
        }
        let start = m.actors[0].position[0];
        tick(&mut m, &mut c, [button_bit(button), 0]);
        let mut entered = m.actors[0].state == state;
        let mut overlap = m.attack_overlap(0);
        let mut displacement = (m.actors[0].position[0] - start).abs();
        let mut poses = Vec::new();
        let mut effects = std::collections::BTreeSet::new();
        for _ in 0..120 {
            tick(&mut m, &mut c, [0, 0]);
            for effect in m.explods().iter().filter(|e| e.owner == 0) {
                effects.insert(effect.action);
                if effect.action == 241 {
                    assert_eq!(effect.angle, 300.);
                }
            }
            entered |= m.actors[0].state == state;
            overlap |= m.attack_overlap(0);
            displacement = displacement.max((m.actors[0].position[0] - start).abs());
            if m.actors[0].state == state
                && poses.last() != Some(&(m.actors[0].render_elapsed(), m.actors[0].velocity[0]))
            {
                poses.push((m.actors[0].render_elapsed(), m.actors[0].velocity[0]));
            }
        }
        assert!(
            if state == 210 {
                effects.contains(&211) && effects.contains(&212)
            } else {
                effects.contains(&241)
            },
            "King {state} missing effects: {effects:?}"
        );
        eprintln!(
            "King {state} distance {distance}: entered {entered}, overlap {overlap}, hits {}, P2 life {}, displacement {displacement}, pose/velocity {poses:?}, diagnostics {:?}",
            m.stats[0].hits, m.actors[1].life, m.diagnostics
        );
        (
            entered,
            overlap,
            m.stats[0].hits,
            m.actors[1].life,
            displacement,
            m.actors[0].state,
        )
    };
    let punch = run('y', 60., 210);
    let kick = run('b', 60., 240);
    let whiff = run('b', 600., 240);
    assert!(
        punch.0 && punch.1 && kick.0 && kick.1 && whiff.0,
        "moves never entered or contact unavailable"
    );
    assert_eq!(punch.2, 1);
    assert_eq!(kick.2, 1);
    assert!(punch.3 < 1000 && kick.3 < 1000);
    assert_eq!(whiff.2, 0);
    assert!(
        whiff.4 < 1.,
        "invalid-element stop must prevent the unbounded slide"
    );
    assert_eq!([punch.5, kick.5, whiff.5], [0; 3]);
}

#[test]
fn legacy_hit_reaction_words_accept_initial_letter_aliases() {
    let cns = COMBAT_CNS.replace("damage=100,0", "damage=100,0\nanimtype=med\nair.animtype=heavy\nfall.animtype=Med\nground.type=hi\nair.type=lo");
    let f = Fixture::new(&cns, COMBAT_COMMON);
    let (mut m, mut c) = f.build_with(COMBAT_AIR, [1., 1.]);
    m.set_combat(true);
    tick(&mut m, &mut c, [button_bit('a'), 0]);
    assert_eq!(m.stats[0].hits, 1);
    assert_eq!(m.actors[1].life, 900);
    assert_eq!(m.actors[1].combat.incoming.anim, 1);
    assert_eq!(m.actors[1].combat.incoming.ground_type, 1);
    assert_eq!(m.actors[1].combat.incoming.air_type, 2);
}

#[test]
fn missing_animation_element_numeric_zero_does_not_skip_velocity_stop() {
    let cns = r#"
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
velset=0,0
[State 200, before second element]
type=VarSet
trigger1=Animelemtime(2)<0
v=4
value=1
[State 200, second element]
type=VarAdd
trigger1=Animelemtime(2)=0
v=5
value=1
[State 200, start movement]
type=VelSet
trigger1=Animelemtime(2)=0
x=10
[State 200, nonexistent shorthand]
type=VarSet
trigger1=Animelem=35
trigger2=Animelem=35, >= 0
v=6
value=1
[State 200, stop]
type=VelSet
trigger1=Animelemtime(35)=0
x=0
[State 200, end]
type=ChangeState
trigger1=AnimTime=0
value=0
ctrl=1
"#;
    let f = Fixture::new(cns, "");
    let (mut m, mut c) = f.build();
    let start = m.actors[0].position[0];
    tick(&mut m, &mut c, [button_bit('a'), 0]);
    for _ in 0..15 {
        tick(&mut m, &mut c, [0, 0]);
    }
    assert_eq!(var(&m, 0, 4), 1);
    assert_eq!(var(&m, 0, 5), 1);
    assert_eq!(var(&m, 0, 6), 0);
    assert_eq!(m.actors[0].position[0], start);
    assert_eq!(m.actors[0].velocity[0], 0.);
    assert_eq!(m.actors[0].state, 0);
    assert!(m.diagnostics.is_empty(), "{:?}", m.diagnostics);
}

#[test]
fn explod_owner_binding_modify_pause_and_remove() {
    let f = Fixture::new(
        r#"
[Statedef 0]
type=S
movetype=I
physics=N
anim=0
ctrl=0
[State 0, effect]
type=Explod
trigger1=time=0
id=42
anim=201
pos=3,-4
scale=2,0.5
bindtime=-1
removetime=-1
ignorehitpause=0
ontop=1
trans=addalpha
alpha=128,256
[State 0, count]
type=VarSet
trigger1=1
v=1
value=NumExplod(42)
[State 0, total]
type=VarSet
trigger1=1
v=2
value=NumExplod
[State 0, modify]
type=ModifyExplod
trigger1=time=2
id=42
scale=1,3
sprpriority=5
[State 0, detach]
type=ExplodBindTime
trigger1=time=3
id=42
time=0
[State 0, remove]
type=RemoveExplod
trigger1=time=4
id=42
"#,
        "",
    );
    let (mut m, mut c) = f.build_with(
        "[Begin Action 0]\n0,0,0,0,2\n[Begin Action 201]\n0,1,0,0,-1",
        [2., 1.],
    );
    m.actors[1].position[0] = 100.; // avoid pushbox overlap at mixed localcoord
    tick(&mut m, &mut c, [0, 0]);
    assert_eq!(m.explods().len(), 2);
    assert_eq!(m.explods()[0].position, [-14., -8.]);
    assert_eq!(m.explods()[1].position, [97., -4.]);
    assert_eq!(m.explods()[0].frame_time, 0);
    assert_eq!(
        m.explods()[0].blend,
        Some(custom_engine::scene::StageBlend::Add(128, 256))
    );
    assert_eq!([var(&m, 0, 1), var(&m, 1, 1), var(&m, 0, 2)], [1, 1, 1]);
    m.actors[0].position[0] -= 5.;
    m.actors[0].combat.pause = 2;
    tick(&mut m, &mut c, [0, 0]);
    assert_eq!(m.explods()[0].frame_time, 0);
    assert_eq!(m.explods()[0].position, [-14., -8.]);
    tick(&mut m, &mut c, [0, 0]);
    tick(&mut m, &mut c, [0, 0]);
    assert_eq!(m.explods()[0].position, [-24., -8.]);
    tick(&mut m, &mut c, [0, 0]);
    assert_eq!(m.explods()[0].scale, [1., 3.]);
    assert_eq!(m.explods()[0].priority, 5);
    assert!(m.explods()[0].ontop);
    tick(&mut m, &mut c, [0, 0]);
    assert_eq!(m.explods().len(), 1);
    let detached = m.explods()[0].position;
    m.actors[0].position[0] -= 10.;
    tick(&mut m, &mut c, [0, 0]);
    assert!(m.explods().is_empty());
    assert_eq!(detached, [-24., -8.]);
}

#[test]
fn explod_finite_cycle_velocity_and_owner_pool_cap() {
    let f = Fixture::new(
        r#"
[Statedef 0]
type=S
movetype=I
physics=N
anim=0
ctrl=0
sprpriority=3
[State 0, effect]
type=Explod
trigger1=time=0
id=4
anim=200
bindtime=0
vel=2,-1
accel=1,1
[State 0, persistent]
type=Explod
trigger1=1
id=7
anim=201
removetime=-1
[State 0, priority]
type=SprPriority
trigger1=time=1
value=8
"#,
        "",
    );
    let (mut m, mut c) = f.build();
    tick(&mut m, &mut c, [0, 0]);
    assert_eq!(m.actors[0].sprpriority, 3);
    let find = |m: &LiveMatch| {
        m.explods()
            .iter()
            .find(|e| e.owner == 0 && e.id == 4)
            .map(|e| (e.position, e.frame_time))
    };
    assert_eq!(find(&m), Some(([-20., 0.], 0)));
    tick(&mut m, &mut c, [0, 0]);
    assert_eq!(m.actors[0].sprpriority, 8);
    assert_eq!(find(&m), Some(([-18., -1.], 1)));
    tick(&mut m, &mut c, [0, 0]);
    assert_eq!(find(&m), Some(([-15., -1.], 2)));
    tick(&mut m, &mut c, [0, 0]);
    assert!(find(&m).is_some());
    tick(&mut m, &mut c, [0, 0]);
    assert!(find(&m).is_none());
    for _ in 0..140 {
        tick(&mut m, &mut c, [0, 0]);
    }
    assert_eq!(m.explods().len(), 128);
    assert_eq!(m.explods().iter().filter(|e| e.owner == 0).count(), 64);
    assert!(m.explods().iter().all(|e| e.id == 7));
}

#[test]
fn explod_remove_on_hit_owner_only_and_explicit_lifetimes() {
    let cns = format!(
        r#"{COMBAT_CNS}
[Statedef -2]
[State -2, hit-sensitive]
type=Explod
trigger1=NumExplod(77)=0
anim=0
id=77
removetime=-1
removeongethit=1
[State -2, fixed lifetime]
type=Explod
trigger1=GameTime=0
anim=0
id=78
removetime=2
"#
    );
    let f = Fixture::new(&cns, COMBAT_COMMON);
    let (mut m, mut c) = f.build_with(COMBAT_AIR, [1., 1.]);
    m.set_combat(true);
    tick(&mut m, &mut c, [button_bit('a'), 0]);
    assert_eq!(m.stats[0].hits, 1);
    assert!(m.explods().iter().any(|e| e.owner == 0 && e.id == 77));
    assert!(!m.explods().iter().any(|e| e.owner == 1 && e.id == 77));
    assert_eq!(m.explods().iter().filter(|e| e.id == 78).count(), 2);
    tick(&mut m, &mut c, [0, 0]);
    assert_eq!(m.explods().iter().filter(|e| e.id == 78).count(), 2);
    tick(&mut m, &mut c, [0, 0]);
    assert_eq!(m.explods().iter().filter(|e| e.id == 78).count(), 0);
}

#[test]
fn visual_helpers_nested_state_binding_and_effect_ownership() {
    let f = Fixture::new(
        r#"
[Statedef -2]
[State -2, root only]
type=VarAdd
trigger1=1
v=5
value=1
[Statedef 0]
physics=N
anim=0
[State 0, spawn]
type=Helper
trigger1=Time=0
id=25
stateno=1000
pos=4,-6
size.xscale=2
[State 0, record]
type=VarSet
trigger1=NumHelper(25)>0
v=0
value=Helper(25),Var(1)
[State 0, own count]
type=VarSet
trigger1=1
v=2
value=NumExplod
[Statedef 1000]
anim=1000
physics=N
[State 1000, own variables]
type=VarAdd
trigger1=IsHelper(25) && !IsHelper(0)
v=1
value=1
[State 1000, bind]
type=BindToRoot
trigger1=1
time=-1
pos=4,-6
[State 1000, spawn child]
type=Helper
trigger1=Time=0
id=26
stateno=1001
[State 1000, effect]
type=Explod
trigger1=Time=0
id=42
anim=1000
postype=p1
pos=0,-2
bindtime=-1
removetime=-1
[State 1000, destroy family]
type=DestroySelf
trigger1=Time=3
recursive=1
removeexplods=1
[Statedef 1001]
anim=1001
physics=N
[State 1001, parent]
type=ParentVarAdd
trigger1=Time=0
v=1
value=10
[State 1001, root]
type=VarSet
trigger1=1
v=9
value=Root,ID
[State 1001, bind]
type=BindToParent
trigger1=1
time=-1
pos=2,-2
[State 1001, angle]
type=AngleDraw
trigger1=1
value=-90
[State 1001, effect]
type=Explod
trigger1=Time=0
id=42
anim=1001
postype=p1
bindtime=-1
removetime=-1
"#,
        "",
    );
    let (mut m,mut c)=f.build_with("[Begin Action 0]\n0,0,0,0,-1\n[Begin Action 1000]\n1,0,0,0,-1\n[Begin Action 1001]\n1,1,0,0,-1",[1.,1.]);
    tick(&mut m, &mut c, [0, 0]);
    assert_eq!(m.helpers().count(), 4);
    assert_eq!(m.explods().len(), 4);
    let p = m.helpers().find(|h| h.root == 0 && h.id == 25).unwrap();
    assert_eq!(p.actor.position, [-16., -6.]);
    assert_eq!(p.actor.vars.read("var", 1).unwrap().integer().unwrap(), 11);
    assert_eq!(p.actor.vars.read("var", 5).unwrap().integer().unwrap(), 0);
    assert_eq!(p.scale[0], 2.);
    let child = m.helpers().find(|h| h.root == 0 && h.id == 26).unwrap();
    assert_eq!(child.actor.position, [-14., -8.]);
    assert_eq!(child.actor.draw_angle, 270.);
    assert_eq!(
        child.actor.vars.read("var", 9).unwrap().integer().unwrap(),
        1
    );
    m.actors[0].position[0] -= 6.;
    tick(&mut m, &mut c, [0, 0]);
    assert_eq!(var(&m, 0, 0), 11);
    assert_eq!(var(&m, 0, 2), 0);
    assert_eq!(
        m.helpers()
            .find(|h| h.root == 0 && h.id == 26)
            .unwrap()
            .actor
            .position,
        [-20., -8.]
    );
    assert_eq!(
        m.explods()
            .iter()
            .filter(|e| e.owner == 0)
            .map(|e| e.position)
            .collect::<Vec<_>>(),
        vec![[-22., -8.], [-20., -8.]]
    );
    for _ in 0..2 {
        tick(&mut m, &mut c, [0, 0]);
    }
    assert_eq!(m.helpers().count(), 0);
    assert!(m.explods().is_empty());
    assert_eq!(m.helper_stats.errors, 0, "{:?}", m.diagnostics);
}

#[test]
fn explod_random_spread_and_legacy_modify_rules() {
    let f = Fixture::new(
        r#"
[Statedef 0]
physics=N
anim=0
[State 0, particle]
type=Explod
trigger1=Time<20
anim=201
pos=0,-60
random=40,80
postype=p1
removetime=-1
[State 0, no explicit postype]
type=ModifyExplod
trigger1=Time=20
id=0
anim=0
pos=800,800
vel=200,200
scale=2,2
"#,
        "",
    );
    let (mut m, mut c) = f.build_with(
        "[Begin Action 0]\n0,0,0,0,-1\n[Begin Action 201]\n1,0,0,0,-1",
        [1., 1.],
    );
    for _ in 0..20 {
        tick(&mut m, &mut c, [0, 0]);
    }
    let positions = m
        .explods()
        .iter()
        .filter(|e| e.owner == 0)
        .map(|e| (e.position[0] as i32, e.position[1] as i32))
        .collect::<std::collections::BTreeSet<_>>();
    assert!(positions.len() > 15);
    assert!(
        positions
            .iter()
            .all(|&(x, y)| (-40..=0).contains(&x) && (-100..=-20).contains(&y))
    );
    assert!(m.explods().iter().all(|e| e.id == 0));
    tick(&mut m, &mut c, [0, 0]);
    assert!(
        m.explods()
            .iter()
            .all(|e| e.action == 201 && e.scale == [2., 2.])
    );
    assert_eq!(
        positions,
        m.explods()
            .iter()
            .filter(|e| e.owner == 0)
            .map(|e| (e.position[0] as i32, e.position[1] as i32))
            .collect()
    );
}

#[test]
#[ignore = "requires authorized local Infernox files"]
fn local_infernox_visual_helpers() {
    let root = PathBuf::from(std::env::var_os("CE_COMPAT_ROOT").unwrap());
    let path = root.join("chars/Infernox-CKOFM/Infernox-CKOFM.def");
    let manifest = Def::load(&path).unwrap();
    let air = custom_engine::catalog::resolve(
        &root,
        path.parent().unwrap(),
        manifest.get("files", "anim").unwrap(),
    )
    .unwrap();
    let scripts = CharacterScripts::load(&root, &path, &|| false).unwrap();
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
    let mut m = LiveMatch::new_with_palettes(
        [p.clone(), p],
        [(-100., 0.), (100., 0.)],
        [1, -1],
        [1., 1.],
        [0, 0],
        [1, 1],
    );
    m.set_combat(true);
    let mut c = [CommandState::new(bank.clone()), CommandState::new(bank)];
    let mut states = std::collections::BTreeSet::new();
    let mut effects = std::collections::BTreeSet::new();
    let mut sounds = Vec::new();
    for _ in 0..360 {
        tick(&mut m, &mut c, [0, 0]);
        sounds.extend(m.drain_sound_events());
        states.extend(
            m.helpers()
                .filter(|h| h.root == 0)
                .map(|h| (h.id, h.actor.state, h.actor.anim)),
        );
        effects.extend(
            m.explods()
                .iter()
                .filter(|e| e.owner == 0)
                .map(|e| e.action),
        );
    }
    eprintln!(
        "Infernox helper states: {states:?}; effect actions {effects:?}; helper errors {}; diagnostics {:?}",
        m.helper_stats.errors, m.diagnostics
    );
    assert!(m.helpers().any(|h| h.root == 0 && h.id == 9500));
    assert!(m.helpers().any(|h| h.root == 0 && h.id == 9501));
    assert!(
        states
            .iter()
            .any(|&(id, _, anim)| id == 9498 && anim == 8034)
    );
    assert!(effects.contains(&8012), "authored idle aura must spawn");
    let helper_cues: Vec<_> = sounds
        .iter()
        .filter_map(|event| match event {
            custom_engine::audio::SoundEvent::Play(cue) if cue.owner == 0 && cue.emitter >= 2 => {
                Some(*cue)
            }
            _ => None,
        })
        .collect();
    assert!(
        helper_cues.iter().any(|c| c.id == (0, 48) && !c.common),
        "{helper_cues:?}"
    );
    assert!(
        helper_cues
            .iter()
            .any(|c| c.id.0 == 901 && (0..=4).contains(&c.id.1) && !c.common),
        "{helper_cues:?}"
    );
    eprintln!(
        "Infernox helper audio: {} cues, breath 0,48 and 901,0..4 confirmed",
        helper_cues.len()
    );
}

#[test]
fn visual_helper_pool_is_bounded_and_reset_releases_entities() {
    let f = Fixture::new(
        r#"
[Statedef 0]
physics=N
anim=0
[State 0, spawn]
type=Helper
trigger1=1
id=9
stateno=1000
[Statedef 1000]
physics=N
anim=0
[State 1000, nested]
type=Helper
trigger1=1
id=9
stateno=1000
"#,
        "",
    );
    let (mut m, mut c) = f.build();
    for _ in 0..20 {
        tick(&mut m, &mut c, [0, 0]);
    }
    assert_eq!(m.helpers().count(), 64);
    assert_eq!(m.helpers().filter(|h| h.root == 0).count(), 32);
    let reset = LiveMatch::new(
        m.programs.clone(),
        [(-20., 0.), (20., 0.)],
        [1, -1],
        [1., 1.],
        [0, 0],
    );
    assert_eq!(reset.helpers().count(), 0);
    assert!(reset.explods().is_empty());
}

#[test]
fn explod_default_anchor_depends_on_declared_mugen_version() {
    for (version, x) in [("1.0", -17.), ("1.1", 3.)] {
        let f = Fixture::new(
            r#"
[Statedef 0]
physics=N
anim=0
[State 0, spawn]
type=Explod
trigger1=Time=0
anim=0
pos=3,-4
removetime=-1
"#,
            "",
        );
        let path = f.0.join("test.def");
        let old = fs::read_to_string(&path).unwrap();
        fs::write(
            &path,
            old.replace("[Info]", &format!("[Info]\nmugenversion={version}")),
        )
        .unwrap();
        let (mut m, mut c) = f.build();
        tick(&mut m, &mut c, [0, 0]);
        assert_eq!(m.explods()[0].position, [x, -4.]);
    }
}

#[test]
fn paired_throw_binds_damages_and_releases_either_player() {
    let cns = COMBAT_CNS.replace(
        "attr=S,NA\ndamage=100,0\npausetime=3,4",
        "attr=,NT\ndamage=45,0\npausetime=0,0\nid=8\np1stateno=801\np2stateno=803\np2facing=1",
    ) + r#"
[Statedef 801]
type=S
movetype=A
physics=N
anim=200
ctrl=0
[State 801, bind]
type=TargetBind
trigger1=Time<3
id=8
pos=18,-10
[State 801, count]
type=VarSet
trigger1=NumTarget(8)=1
v=4
value=1
[State 801, damage]
type=TargetLifeAdd
trigger1=Time=2
id=8
value=-100
[State 801, release]
type=TargetState
trigger1=Time=3
id=8
value=804
[State 801, finish]
type=ChangeState
trigger1=Time=4
value=0
ctrl=1
[Statedef 803]
type=S
movetype=H
physics=N
ctrl=0
[Statedef 804]
type=S
movetype=H
physics=N
[State 804, own state]
type=SelfState
trigger1=Time=2
value=0
ctrl=1
"#;
    let f = Fixture::new(&cns, COMBAT_COMMON);
    for i in 0..2 {
        let j = 1 - i;
        let (mut m, mut c) = f.build_with(COMBAT_AIR, [1., 1.]);
        m.set_combat(true);
        let mut keys = [0, 0];
        keys[i] = button_bit('a');
        tick(&mut m, &mut c, keys);
        assert_eq!(m.actors[i].state, 801, "{:?}", m.diagnostics);
        assert_eq!(m.actors[j].state, 803);
        assert_eq!(m.actors[j].life, 955);
        tick(&mut m, &mut c, [0, 0]);
        assert_eq!(var(&m, i, 4), 1);
        assert!(
            (m.actors[j].position[0]
                - m.actors[i].position[0]
                - 18. * f64::from(m.actors[i].facing))
            .abs()
                < 0.001
        );
        assert_eq!(m.actors[j].position[1], -10.);
        for _ in 0..20 {
            tick(&mut m, &mut c, [0, 0]);
        }
        assert_eq!(m.actors[j].life, 855);
        assert_eq!(m.actors[j].state, 0);
        assert_eq!(m.actors[j].state_owner, j);
        assert_eq!(m.actors[i].state, 0);
        assert_eq!(
            [m.stats[0].errors, m.stats[1].errors],
            [0, 0],
            "{:?}",
            m.diagnostics
        );
    }
}

#[test]
#[ignore = "requires authorized Akuma HY files in CE_COMPAT_ROOT"]
fn local_akuma_grab_800_and_900() {
    for (button, start, release) in [('y', 801, 805), ('b', 901, 905)] {
        for i in 0..2 {
            let (mut m, mut c) = roster_pair("chars/AkumaHY/AkumaHY.def");
            m.set_stage_bounds((-300., 300.));
            m.actors[0].position = [-17., 0.];
            m.actors[1].position = [17., 0.];
            m.set_combat(true);
            for _ in 0..15 {
                tick(&mut m, &mut c, [0, 0]);
            }
            let j = 1 - i;
            let before = m.actors[j].life;
            c[i].advance(
                InputFrame {
                    x: m.actors[i].facing,
                    buttons: button_bit(button),
                    ..Default::default()
                },
                m.actors[i].facing,
            );
            c[j].advance(InputFrame::default(), m.actors[j].facing);
            m.advance([Some(&c[0]), Some(&c[1])]);
            let mut attacker = std::collections::BTreeSet::new();
            let mut defender = std::collections::BTreeSet::new();
            for _ in 0..500 {
                attacker.insert(m.actors[i].state);
                defender.insert(m.actors[j].state);
                tick(&mut m, &mut c, [0, 0]);
            }
            eprintln!(
                "grab {button} P{}: {attacker:?}, victim {defender:?}; life {} -> {}; diagnostics {:?}",
                i + 1,
                before,
                m.actors[j].life,
                m.diagnostics
            );
            assert!(attacker.contains(&start));
            assert!(defender.contains(&release));
            assert!(m.actors[j].life < before - 45);
            assert_eq!(m.actors[j].state_owner, j);
            assert_eq!(m.actors[j].state, 0);
        }
    }
}

#[test]
#[ignore = "requires authorized Akuma HY files in CE_COMPAT_ROOT"]
fn local_akuma_spinning_custom_reaction() {
    for i in 0..2 {
        let (mut m, mut c) = roster_pair("chars/AkumaHY/AkumaHY.def");
        m.set_stage_bounds((-160., 160.));
        m.set_gameplay_edges((-150., 150.));
        m.actors[0].position = [-17., 0.];
        m.actors[1].position = [17., 0.];
        m.set_combat(true);
        for _ in 0..15 {
            tick(&mut m, &mut c, [0, 0]);
        }
        // Start at the third authored knee attack to isolate contact and
        // foreign-state recovery from the earlier command-chain timing.
        let a = &mut m.actors[i];
        a.state = 1102;
        a.anim = 1102;
        a.anim_elapsed = 0;
        a.time = 0;
        a.ctrl = false;
        a.move_type = 'a';
        a.velocity = [0., 0.];
        let j = 1 - i;
        let mut states = std::collections::BTreeSet::new();
        let mut rotated = false;
        for _ in 0..400 {
            tick(&mut m, &mut c, [0, 0]);
            states.insert(m.actors[j].state);
            if m.actors[j].state == 1110 && m.actors[j].draw_angle != 0. {
                rotated = true;
            }
        }
        eprintln!(
            "spin P{}: {states:?}; rotated={rotated}; diagnostics {:?}",
            i + 1,
            m.diagnostics
        );
        assert!(states.contains(&1110) && states.contains(&1111) && rotated);
        assert_eq!(m.actors[j].state_owner, j);
        assert_eq!(m.actors[j].state, 0);
    }
}

#[test]
fn victim_only_throw_and_pre_update_bind_are_symmetric() {
    let cns = COMBAT_CNS.replace(
        "attr=S,NA\ndamage=100,0\npausetime=3,4",
        "attr=,ST\ndamage=0,0\npausetime=0,0\np2stateno=803",
    ).replace("[State 200, confirmed]", "[State 200, followup]\ntype=ChangeState\ntrigger1=P2StateNo=803\nvalue=801\n[State 200, confirmed]") + r#"
[Statedef 801]
type=S
movetype=A
physics=N
anim=200
[State 801, width]
type=Width
trigger1=1
edge=30,0
[State 801, bind]
type=TargetBind
trigger1=1
pos=28,-10
[State 801, change victim]
type=TargetState
trigger1=Time=0
value=804
[Statedef 803]
type=S
movetype=H
physics=N
ctrl=0
[Statedef 804]
type=S
movetype=H
physics=N
[State 804, foreign animation]
type=ChangeAnim2
trigger1=Time=0
value=200
[State 804, authored offset]
type=PosAdd
trigger1=1
y=-2
[State 804, damage]
type=LifeAdd
trigger1=Time=0
value=-20
absolute=1
"#;
    let f = Fixture::new(&cns, COMBAT_COMMON);
    for i in 0..2 {
        let j = 1 - i;
        let (mut m, mut c) = f.build_with(COMBAT_AIR, [1., 1.]);
        m.set_combat(true);
        let mut keys = [0, 0];
        keys[i] = button_bit('a');
        tick(&mut m, &mut c, keys);
        assert_eq!(m.actors[j].state, 803, "{:?}", m.diagnostics);
        assert_eq!(m.actors[i].state, 200);
        // Set up a corner after contact, before the throw follow-up.
        let face = f64::from(m.actors[i].facing);
        m.set_stage_bounds((-100., 100.));
        m.set_screen_limits((-100., 100.), 200.);
        m.actors[i].position[0] = 90. * face;
        tick(&mut m, &mut c, [0, 0]);
        assert_eq!(m.actors[i].state, 801, "{:?}", m.diagnostics);
        assert_eq!(m.actors[j].state, 804);
        assert_eq!(m.actors[j].anim_owner, i);
        assert_eq!(m.actors[j].anim, 200);
        assert_eq!(m.actors[i].position[0], 70. * face);
        assert_eq!(m.actors[j].position, [98. * face, -12.]);
        assert_eq!(m.actors[j].life, m.actors[j].life_max - 20);
    }
}

#[test]
#[ignore = "requires authorized Akuma HY and Infernox files in CE_COMPAT_ROOT"]
fn local_mixed_grabs() {
    let base = PathBuf::from(std::env::var_os("CE_COMPAT_ROOT").unwrap());
    let load = |folder: &str, relative: &str| {
        let root = base.join(folder);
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
        let program = Arc::new(
            RuntimeProgram::build(
                &scripts,
                trig,
                animations(&Def::load(&air).unwrap()),
                &|| false,
            )
            .unwrap(),
        );
        (program, cmds)
    };
    let chars = [
        load(
            "infernox-cd-diagnostic",
            "chars/Infernox-CKOFM/Infernox-CKOFM.def",
        ),
        load("akuma-diagnostic", "chars/AkumaHY/AkumaHY.def"),
    ];
    for (attacker, button, state, victim_state) in [
        (0, 'y', 801, 812),
        (0, 'b', 801, 812),
        (1, 'y', 801, 805),
        (1, 'b', 901, 905),
    ] {
        for i in 0..2 {
            let j = 1 - i;
            let slots = if i == 0 {
                [attacker, 1 - attacker]
            } else {
                [1 - attacker, attacker]
            };
            let mut m = LiveMatch::new(
                slots.map(|s| chars[s].0.clone()),
                [(-17., 0.), (17., 0.)],
                [1, -1],
                [1., 1.],
                [0, 0],
            );
            let mut c = slots.map(|s| CommandState::new(chars[s].1.clone()));
            m.set_stage_bounds((-300., 300.));
            m.set_combat(true);
            for _ in 0..15 {
                tick(&mut m, &mut c, [0, 0]);
            }
            let before = m.actors[j].life;
            c[i].advance(
                InputFrame {
                    x: m.actors[i].facing,
                    buttons: button_bit(button),
                    ..Default::default()
                },
                m.actors[i].facing,
            );
            c[j].advance(InputFrame::default(), m.actors[j].facing);
            m.advance([Some(&c[0]), Some(&c[1])]);
            let mut attack_states = std::collections::BTreeSet::new();
            let mut victim_states = std::collections::BTreeSet::new();
            for _ in 0..500 {
                attack_states.insert(m.actors[i].state);
                victim_states.insert(m.actors[j].state);
                tick(&mut m, &mut c, [0, 0]);
            }
            eprintln!(
                "character {attacker} P{} {button}: {attack_states:?} / {victim_states:?}; life {before} -> {}; diagnostics {:?}",
                i + 1,
                m.actors[j].life,
                m.diagnostics
            );
            assert!(attack_states.contains(&state));
            assert!(victim_states.contains(&victim_state));
            assert!(m.actors[j].life < before);
            assert_eq!(m.actors[j].state_owner, j);
        }
    }
}

#[test]
fn hit_sparks_contact_defaults_disabled_and_hitpause() {
    let air = format!("{COMBAT_AIR}\n[Begin Action 6000]\n0,0,0,0,2\n0,0,1,0,3");
    for (field, expected, common) in [
        ("sparkno=S6000", Some(6000), false),
        ("sparkno=-1", None, false),
        ("sparkno=7", Some(7), true),
        ("sparkno=-2", Some(7), true),
        ("", Some(7), true),
    ] {
        let source = format!(
            "[Data]\nsparkno=7\n{}",
            COMBAT_CNS.replace(
                "damage=100,0",
                &format!("damage=100,0\nsparkxy=4,-22\n{field}")
            )
        );
        let f = Fixture::new(&source, COMBAT_COMMON);
        let (mut m, mut c) = f.build_with(&air, [1., 1.]);
        m.set_common_sparks(Arc::new(animations(&Def::parse(
            "[Begin Action 7]\n0,0,0,0,5",
        ))));
        m.set_combat(true);
        tick(&mut m, &mut c, [0, 0]);
        assert!(m.hit_sparks().is_empty());
        tick(&mut m, &mut c, [button_bit('a'), 0]);
        assert_eq!(m.actors[1].life, 900);
        assert_eq!(
            m.hit_sparks().first().map(|s| s.reference.action),
            expected,
            "{field}"
        );
        if expected.is_some() {
            let spark = &m.hit_sparks()[0];
            assert_eq!(spark.reference.common, common);
            assert_eq!(spark.position, [0., -22.]);
            assert_eq!(spark.facing, 1);
            assert_eq!(spark.elapsed, 0);
            tick(&mut m, &mut c, [0, 0]);
            assert_eq!(m.hit_sparks()[0].elapsed, 1);
            for _ in 0..4 {
                tick(&mut m, &mut c, [0, 0]);
            }
            assert!(m.hit_sparks().is_empty());
        }
    }
}
#[test]
fn guard_spark_is_independent_from_hit_spark() {
    let f = guard_fixture(
        "guardflag=M",
        "sparkno=-1\nguard.sparkno=s6020\nsparkxy=4,-20",
    );
    let air =
        format!("{COMBAT_AIR}\n[Begin Action 140]\n0,0,0,0,2\n[Begin Action 6020]\n0,0,0,0,4");
    let (mut m, mut c) = f.build_with(&air, [1., 1.]);
    m.set_combat(true);
    guard_tick(&mut m, &mut c, true, 1, 0);
    assert_eq!(m.actors[1].life, 993);
    assert_eq!(m.hit_sparks().len(), 1);
    assert_eq!(m.hit_sparks()[0].reference.action, 6020);
    assert!(!m.hit_sparks()[0].reference.common);
}

#[test]
fn spark_misses_do_not_spawn_and_facing_mirrors_world_offset() {
    let source = COMBAT_CNS.replace("damage=100,0", "damage=100,0\nsparkno=s6000\nsparkxy=4,-22");
    let air = format!("{COMBAT_AIR}\n[Begin Action 6000]\n0,0,0,0,5");
    let f = Fixture::new(&source, COMBAT_COMMON);
    let (mut m, mut c) = f.build_with(&air, [1., 1.]);
    m.set_combat(true);
    m.actors[0].position[0] = -150.;
    tick(&mut m, &mut c, [button_bit('a'), 0]);
    assert!(m.hit_sparks().is_empty());
    assert_eq!(m.actors[1].life, 1000);
    let (mut m, mut c) = f.build_with(&air, [1., 1.]);
    m.set_combat(true);
    // Reflect the match and shift to a nonzero world origin.
    m.actors[0].position[0] = 120.;
    m.actors[1].position[0] = 80.;
    m.actors[0].facing = -1;
    m.actors[1].facing = 1;
    tick(&mut m, &mut c, [button_bit('a'), 0]);
    assert_eq!(m.actors[1].life, 900);
    assert_eq!(m.hit_sparks()[0].position, [100., -22.]);
    assert_eq!(m.hit_sparks()[0].facing, -1);
}

#[test]
fn hitdef_snap_and_limits_place_victim_with_coordinates_and_facing() {
    // With axes 40 apart, the standard hurtboxes reach only 12 + 24.
    // No separation: mindist clamps to 45. Wider hurtboxes overlap,
    // so grounded width separation still produces 48 before contact.
    let wide = COMBAT_AIR.replace("-12,-35,12,0", "-16,-35,16,0");
    for (field, air, expected) in [
        ("snap=60,-40", COMBAT_AIR, [60., -40.]),
        ("mindist=45,-30\nmaxdist=50,-20", COMBAT_AIR, [45., -20.]),
        ("mindist=45,-30\nmaxdist=50,-20", wide.as_str(), [48., -20.]),
    ] {
        let source = COMBAT_CNS.replace("damage=100,0", &format!("damage=100,0\n{field}"));
        let f = Fixture::new(&source, COMBAT_COMMON);
        for face in [-1, 1] {
            let (mut m, mut c) = f.build_with(air, [1., 2.]);
            m.set_combat(true);
            m.actors[0].position = [-20. * f64::from(face), 0.];
            m.actors[0].facing = face;
            m.actors[1].position = [10. * f64::from(face), 0.];
            m.actors[1].facing = -face;
            tick(&mut m, &mut c, [button_bit('a'), 0]);
            assert_eq!(m.actors[1].life, 900, "{field}: {:?}", m.diagnostics);
            let dx = (m.actors[1].position[0] * 2. - m.actors[0].position[0]) * f64::from(face);
            assert_eq!([dx, m.actors[1].position[1] * 2.], expected, "{field}");
        }
    }
}

#[test]
fn common_explod_uses_shared_timeline_not_character_action() {
    let f = Fixture::new(
        r#"
[Statedef 0]
physics=N
anim=0
[State 0, fx]
type=Explod
trigger1=time=0
anim=F64
ownpal=1
remappal=42,10
pos=8,-15
postype=p1
bindtime=-1
removetime=-2
"#,
        "",
    );
    let (mut m, mut c) = f.build_with(
        "[Begin Action 0]\n0,0,0,0,-1\n[Begin Action 64]\n1,0,0,0,10",
        [1., 1.],
    );
    m.set_common_sparks(Arc::new(animations(&Def::parse(
        "[Begin Action 64]\n2,0,0,0,3",
    ))));
    tick(&mut m, &mut c, [0, 0]);
    assert_eq!(m.explods().len(), 2);
    assert!(
        m.explods()
            .iter()
            .all(|e| e.common && e.action == 64 && e.remappal.is_none())
    );
    assert_eq!(m.explods()[0].position, [-12., -15.]);
    for _ in 0..3 {
        tick(&mut m, &mut c, [0, 0]);
    }
    assert!(m.explods().is_empty());
}

#[test]
#[ignore = "requires authorized Akuma HY files in CE_COMPAT_ROOT"]
fn local_akuma_dp_followup_contact_and_snap() {
    for i in 0..2 {
        let (mut m, mut c) = roster_pair("chars/AkumaHY/AkumaHY.def");
        m.set_stage_bounds((-300., 300.));
        m.actors[0].position = [-17., 0.];
        m.actors[1].position = [17., 0.];
        m.set_combat(true);
        for _ in 0..15 {
            tick(&mut m, &mut c, [0, 0]);
        }
        let j = 1 - i;
        let facing = m.actors[i].facing;
        for (x, y, b) in [(0, 1, 0), (-facing, 0, 0), (-facing, 0, button_bit('a'))] {
            c[i].advance(InputFrame { x, y, buttons: b }, m.actors[i].facing);
            c[j].advance(InputFrame::default(), m.actors[j].facing);
            m.advance([Some(&c[0]), Some(&c[1])]);
        }
        assert_eq!(m.actors[i].state, 1500, "{:?}", m.diagnostics);
        let mut states = std::collections::BTreeSet::new();
        let mut effects = std::collections::BTreeSet::new();
        let mut previous_hits = 0;
        for k in 0..240 {
            states.insert(m.actors[i].state);
            effects.extend(
                m.explods()
                    .iter()
                    .filter(|e| e.owner == i)
                    .map(|e| e.action),
            );
            // Press during the authored followup window, after hitpause.
            let a = &m.actors[i];
            let b = if a.state == 1500 && a.time >= 14 && a.time <= 20 && k % 2 == 0 {
                button_bit('a')
            } else {
                0
            };
            let mut buttons = [0, 0];
            buttons[i] = b;
            tick(&mut m, &mut c, buttons);
            if m.actors[i].combat.hits != previous_hits {
                eprintln!(
                    "P{} tick {k} hit {} state {} victim {} dx {:.2} dy {:.2}",
                    i + 1,
                    m.actors[i].combat.hits,
                    m.actors[i].state,
                    m.actors[j].state,
                    (m.actors[j].position[0] - m.actors[i].position[0])
                        * f64::from(m.actors[i].facing),
                    m.actors[j].position[1] - m.actors[i].position[1]
                );
                previous_hits = m.actors[i].combat.hits;
                if m.actors[i].state == 1501 {
                    let dx = (m.actors[j].position[0] - m.actors[i].position[0])
                        * f64::from(m.actors[i].facing);
                    let dy = m.actors[j].position[1] - m.actors[i].position[1];
                    assert!((dx - 60.).abs() < 0.01 && (dy + 40.).abs() < 0.01);
                }
            }
        }
        eprintln!(
            "DP states {states:?} effects {effects:?} hits {previous_hits}; diagnostics {:?}",
            m.diagnostics
        );
        assert!(states.contains(&1501));
        assert_eq!(previous_hits, 4);
        assert!(effects.contains(&1502) && effects.contains(&1503));
    }
}

#[test]
#[ignore = "requires authorized Akuma HY files in CE_COMPAT_ROOT"]
fn local_akuma_chop_bound_flame_offsets() {
    for i in 0..2 {
        let (mut m, mut c) = roster_pair("chars/AkumaHY/AkumaHY.def");
        m.set_stage_bounds((-300., 300.));
        m.actors[0].position = [-35., 0.];
        m.actors[1].position = [35., 0.];
        m.set_combat(true);
        for _ in 0..15 {
            tick(&mut m, &mut c, [0, 0]);
        }
        let j = 1 - i;
        let facing = m.actors[i].facing;
        for (x, y, b) in [(0, 1, 0), (-facing, 0, 0), (-facing, 0, button_bit('x'))] {
            c[i].advance(InputFrame { x, y, buttons: b }, m.actors[i].facing);
            c[j].advance(InputFrame::default(), m.actors[j].facing);
            m.advance([Some(&c[0]), Some(&c[1])]);
        }
        assert_eq!(m.actors[i].state, 1300);
        let mut seen = std::collections::BTreeSet::new();
        for _ in 0..100 {
            tick(&mut m, &mut c, [0, 0]);
            for effect in m.explods().iter().filter(|e| e.owner == i) {
                let (x, y, v) = match effect.action {
                    1301 => (40., -120., -1),
                    1302 => (30., -10., 1),
                    _ => continue,
                };
                let pos = m.actors[i].position;
                assert!((effect.position[0] - pos[0] - x * f64::from(facing)).abs() < 0.01);
                assert!((effect.position[1] - pos[1] - y).abs() < 0.01);
                assert_eq!(effect.vfacing, v);
                assert_eq!(effect.facing, facing);
                seen.insert(effect.action);
            }
        }
        assert_eq!(seen.into_iter().collect::<Vec<_>>(), [1301, 1302]);
    }
}

#[test]
fn scripted_pause_clocks_helpers_explods_and_superflash() {
    let f = Fixture::new(
        r#"
[Statedef 0]
type=S
movetype=I
physics=N
anim=0
ctrl=0
[State 0, frozen effect]
type=Explod
trigger1=time=0
id=1
anim=201
removetime=-1
bindtime=0
vel=1,0
[State 0, free effect]
type=Explod
trigger1=time=0
id=2
anim=201
removetime=-1
bindtime=0
pausemovetime=-1
supermove=1
vel=1,0
[State 0, helper]
type=Helper
trigger1=time=0
id=3
stateno=300
pausemovetime=2
supermovetime=1
[State 0, pause]
type=Pause
trigger1=time=0 && pos x < 0
time=4
movetime=2
pausebg=0
[State 0, super]
type=SuperPause
trigger1=time=1 && pos x < 0
time=3
movetime=1
anim=S200
pos=5,-6
sound=S1,2
poweradd=100
[Statedef 300]
type=S
physics=N
anim=0
"#,
        "",
    );
    let (mut m, mut c) = f.build();
    tick(&mut m, &mut c, [0, 0]);
    assert_eq!(m.active_pause(), None);
    assert_eq!(m.actors.each_ref().map(|a| a.time), [1, 1]);
    tick(&mut m, &mut c, [0, 0]);
    assert_eq!(m.active_pause(), Some((false, 3)));
    assert!(!m.background_paused());
    assert_eq!(m.actors.each_ref().map(|a| a.time), [2, 1]);
    assert_eq!(m.actors[0].power, 100);
    assert_eq!(m.hit_sparks().len(), 1);
    assert_eq!(m.hit_sparks()[0].position, [-15., -6.]);
    assert_eq!(m.hit_sparks()[0].elapsed, 0);
    assert!(
        m.drain_sound_events()
            .any(|ev| matches!(ev, custom_engine::audio::SoundEvent::Play(cue) if cue.id == (1,2)))
    );
    tick(&mut m, &mut c, [0, 0]);
    assert_eq!(m.active_pause(), Some((true, 2)));
    assert!(m.background_paused());
    assert_eq!(m.darken_owner(), Some(0));
    assert_eq!(m.actors.each_ref().map(|a| a.time), [3, 1]);
    assert_eq!(m.hit_sparks()[0].elapsed, 1);
    for _ in 0..2 {
        tick(&mut m, &mut c, [0, 0]);
    }
    assert_eq!(m.active_pause(), Some((true, 0)));
    assert_eq!(m.actors.each_ref().map(|a| a.time), [3, 1]);
    assert_eq!(m.darken_owner(), None);
    tick(&mut m, &mut c, [0, 0]);
    assert_eq!(m.active_pause(), Some((false, 2)));
    assert_eq!(m.actors.each_ref().map(|a| a.time), [4, 1]);
    for _ in 0..2 {
        tick(&mut m, &mut c, [0, 0]);
    }
    assert_eq!(m.actors.each_ref().map(|a| a.time), [4, 1]);
    assert!(m.helpers().all(|h| h.actor.time == 4));
    assert!(m.explods().iter().filter(|e| e.id == 1).all(|e| e.age == 0));
    assert!(m.explods().iter().filter(|e| e.id == 2).all(|e| e.age == 7));
    assert!(m.hit_sparks().is_empty());
    tick(&mut m, &mut c, [0, 0]);
    assert_eq!(m.active_pause(), None);
    assert_eq!(m.actors.each_ref().map(|a| a.time), [5, 2]);
    assert!(m.diagnostics.is_empty(), "{:?}", m.diagnostics);
}

#[test]
fn scripted_pause_end_buffer_and_last_writer() {
    let f = Fixture::new(
        r#"
[Statedef 0]
type=S
movetype=I
physics=N
anim=0
ctrl=1
[State 0, initial]
type=Pause
trigger1=time=0
time=ifelse(pos x < 0,8,4)
movetime=99
endcmdbuftime=2
[Statedef 200]
type=S
physics=N
anim=200
ctrl=0
"#,
        "",
    );
    let (mut m, mut c) = f.build();
    tick(&mut m, &mut c, [0, 0]);
    tick(&mut m, &mut c, [button_bit('a'), 0]);
    assert_eq!(m.active_pause(), Some((false, 3)));
    tick(&mut m, &mut c, [0, 0]);
    assert!(!c[0].active("tap"));
    assert!(m.end_command_buffer(1));
    tick(&mut m, &mut c, [0, button_bit('a')]);
    tick(&mut m, &mut c, [0, 0]);
    assert_eq!(m.actors.each_ref().map(|a| a.state), [0, 0]);
    tick(&mut m, &mut c, [0, 0]);
    assert_eq!(m.actors.each_ref().map(|a| a.state), [0, 200]);
    assert!(m.diagnostics.is_empty(), "{:?}", m.diagnostics);
}

#[test]
#[ignore = "requires local authorized AkumaHY character"]
fn local_akuma_superpause_lv1() {
    let (mut m, mut c) = roster_pair("chars/AkumaHY/AkumaHY.def");
    m.set_combat(true);
    m.actors[0].power = 3000;
    for _ in 0..15 {
        tick(&mut m, &mut c, [0, 0]);
    }
    let facing = m.actors[0].facing;
    for (x, y, b) in [
        (0, 1, 0),
        (facing, 0, 0),
        (0, 1, 0),
        (facing, 0, button_bit('x')),
    ] {
        c[0].advance(InputFrame { x, y, buttons: b }, m.actors[0].facing);
        c[1].advance(InputFrame::default(), m.actors[1].facing);
        m.advance([Some(&c[0]), Some(&c[1])]);
    }
    assert_eq!(m.actors[0].state, 2000, "{:?}", m.diagnostics);
    let mut frozen_ticks = 0;
    for _ in 0..90 {
        let before = (
            m.actors[1].time,
            m.actors[1].position,
            m.actors[1].render_elapsed(),
        );
        tick(&mut m, &mut c, [0, 0]);
        if let Some((true, _)) = m.active_pause() {
            frozen_ticks += 1;
            assert_eq!(
                (
                    m.actors[1].time,
                    m.actors[1].position,
                    m.actors[1].render_elapsed()
                ),
                before
            );
        }
    }
    assert_eq!(frozen_ticks, 58, "{:?}", m.diagnostics);
}

#[test]
fn superpause_unhittable_does_not_make_the_opponent_immune() {
    for unhittable in [0, 1] {
        let cns = COMBAT_CNS.replace(
            "[Statedef 200]",
            &format!(
                r#"
[State 0, super]
type=SuperPause
trigger1=time=0 && pos x < 0
time=3
movetime=0
unhittable={unhittable}
anim=-1
sound=-1
[Statedef 200]"#
            ),
        );
        let f = Fixture::new(&cns, COMBAT_COMMON);
        let (mut m, mut c) = f.build_with(COMBAT_AIR, [1., 1.]);
        m.set_combat(true);
        tick(&mut m, &mut c, [0, button_bit('a')]);
        assert_eq!(
            m.actors[0].life,
            if unhittable == 1 { 1000 } else { 900 },
            "{:?}",
            m.diagnostics
        );
        assert!(m.hit_sparks().is_empty());
        assert!(m.diagnostics.is_empty(), "{:?}", m.diagnostics);
    }
}

#[test]
#[ignore = "requires local authorized AkumaHY character"]
fn local_akuma_neomax_root_ap_hit() {
    let (mut m, mut c) = roster_pair("chars/AkumaHY/AkumaHY.def");
    m.set_combat(true);
    m.actors[0].power = 3000;
    m.actors[0].position[0] = -100.;
    m.actors[1].position[0] = 100.;
    for _ in 0..15 {
        tick(&mut m, &mut c, [0, 0]);
    }
    let facing = m.actors[0].facing;
    for (x, y, b) in [
        (0, 1, 0),
        (facing, 0, 0),
        (0, 1, 0),
        (facing, 0, button_bit('z')),
    ] {
        player_input(&mut m, &mut c, x, y, b);
    }
    assert_eq!(m.actors[0].state, 2600, "{:?}", m.diagnostics);
    let hp = m.actors[1].life;
    let mut contacted = false;
    let mut seen = [false; 2];
    let mut peaks = [0f32; 3];
    for t in 0..2500 {
        tick(&mut m, &mut c, [0, 0]);
        for fx in m.explods().iter().filter(|fx| fx.owner == 0) {
            if matches!(fx.action, 2608 | 2609) {
                seen[(fx.action - 2608) as usize] = true;
            }
        }
        if m.actors[0].state == 2601 && m.actors[0].time == 312 {
            assert!(
                m.actors[1].position[0].abs() < 0.01,
                "rush target drifted: {:?}",
                m.actors[1].position
            );
        }
        if let Some(zoom) = m.script_zoom() {
            for h in m
                .helpers()
                .filter(|h| (420431..=420433).contains(&h.actor.state))
            {
                let idx = (h.actor.state - 420431) as usize;
                peaks[idx] = peaks[idx].max(zoom.scale);
            }
        }
        if m.actors[0].state == 2601 && !contacted {
            contacted = true;
            eprintln!(
                "NEOMAX contact tick {t}: {:?}, HP {}",
                m.actors.each_ref().map(|a| a.state),
                m.actors[1].life
            );
            assert!(m.actors[1].life < hp);
            assert_eq!(m.actors[1].state, 2610);
        }
        if t % 250 == 0 {
            eprintln!(
                "{t}: states {:?}, HP {}",
                m.actors.each_ref().map(|a| a.state),
                m.actors[1].life
            );
        }
    }
    assert!(contacted, "{:?}", m.diagnostics);
    assert_eq!(seen, [true, true], "missing screen effect");
    assert!(
        peaks[0] > 1.9 && peaks[1] >= 1.49 && peaks[2] >= 1.99,
        "missing cinematic zoom: {peaks:?}"
    );
    assert!(m.script_zoom().is_none());
    assert_eq!(
        m.actors[1].life, 0,
        "authored finishing TargetLifeAdd must execute"
    );
    assert_eq!(m.actors[0].state, 0, "NEOMAX must return to idle");
    eprintln!(
        "NEOMAX end states {:?}, HP {}, diagnostics {:?}",
        m.actors.each_ref().map(|a| a.state),
        m.actors[1].life,
        m.diagnostics
    );
}

#[test]
fn root_hitdef_projectile_attribute_is_not_a_projectile_entity() {
    for attr in [",AP", "S,NP", "S,SP", "S,HP"] {
        let source = COMBAT_CNS.replace("attr=S,NA", &format!("attr={attr}"));
        let f = Fixture::new(&source, COMBAT_COMMON);
        let (mut m, mut c) = f.build_with(COMBAT_AIR, [1., 1.]);
        m.set_combat(true);
        tick(&mut m, &mut c, [button_bit('a'), 0]);
        assert_eq!(m.actors[1].life, 900, "{attr}: {:?}", m.diagnostics);
    }
}

#[test]
fn super_visual_effects_have_independent_clocks_and_camera_coordinates() {
    let source = COMBAT_CNS.replace(
        "[Statedef 200]",
        r#"
[State 0, color]
type=BGPalFX
trigger1=time=0 && teamside=1
time=4
mul=128,64,256
sinadd=20,40,60,4
[State 0, actor]
type=PalFX
trigger1=time=0 && teamside=1
time=4
add=20,30,40
[State 0, flash]
type=EnvColor
trigger1=time=0 && teamside=1
value=30,60,90
time=1
under=1
[State 0, shake]
type=EnvShake
trigger1=time=0 && teamside=1
time=3
freq=90
ampl=6
[State 0, zoom]
type=Zoom
trigger1=time=0 && teamside=1
scale=2
pos=pos x,0
[State 0, pos roundtrip]
type=PosSet
trigger1=time=0 && teamside=1
x=pos x
[State 0, pause]
type=SuperPause
trigger1=time=0 && teamside=1
time=3
movetime=0
darken=0
anim=-1
sound=-1
[Statedef 200]"#,
    );
    let f = Fixture::new(&source, COMBAT_COMMON);
    let (mut m, mut c) = f.build_with(COMBAT_AIR, [1., 1.]);
    m.set_combat(true);
    m.set_camera_center(40.);
    let positions = m.actors.each_ref().map(|a| a.position);
    tick(&mut m, &mut c, [0, 0]);
    assert_eq!(m.actors.each_ref().map(|a| a.position), positions);
    assert_eq!(m.background_palette().mul, [128, 64, 256]);
    assert_eq!(m.actors[0].palette_effect().add, [20, 30, 40]);
    assert_eq!(m.actors[1].palette_effect(), Default::default());
    assert_eq!(m.environment_color(), Some(([30, 60, 90], true)));
    assert_eq!(m.screen_shake(), 6.);
    assert_eq!(
        m.script_zoom().unwrap().offset[0],
        positions[0][0] as f32 - 40.
    );
    tick(&mut m, &mut c, [0, 0]);
    assert_eq!(m.background_palette().add, [20, 40, 60]);
    assert_eq!(m.environment_color(), None);
    assert!(m.script_zoom().is_none());
    assert_eq!(m.actors[0].palette_effect().add, [20, 30, 40]); // frozen owner
    for _ in 0..3 {
        tick(&mut m, &mut c, [0, 0]);
    }
    assert_eq!(m.background_palette(), Default::default());
    assert_eq!(m.screen_shake(), 0.);
    assert_eq!(m.actors[0].palette_effect().add, [20, 30, 40]);
    assert_eq!(m.actors.each_ref().map(|a| a.position), positions);
    assert!(m.diagnostics.is_empty(), "{:?}", m.diagnostics);
}

#[test]
fn super_edges_follow_screen_not_camera_or_shake() {
    use custom_engine::stage_scene::{Camera, project_origin};
    let mut script = String::from(
        "[Statedef 0]\ntype=S\nmovetype=I\nphysics=N\nanim=0\n[State 0, stage]\ntype=AssertSpecial\ntrigger1=time=0\nflag=nobg\nflag2=nofg\n",
    );
    for edge in ["back", "front", "left", "right"] {
        script.push_str(&format!("[State 0, edge]\ntype=Explod\ntrigger1=time=0\nanim=201\npos=12,40\npostype={edge}\nremovetime=-1\n"));
    }
    let f = Fixture::new(&script, "");
    let (mut m, mut c) = f.build_with(
        "[Begin Action 0]\n0,0,0,0,2\n[Begin Action 201]\n0,1,0,0,-1",
        [1., 1.],
    );
    m.actors[0].facing = 1;
    m.actors[1].facing = -1;
    tick(&mut m, &mut c, [0, 0]);
    assert_eq!(m.hidden_stage_layers(), [true, true]);
    for owner in 0..2 {
        let poses: Vec<_> = m.explods().iter().filter(|e| e.owner == owner).collect();
        assert_eq!(poses.len(), 4);
        let expected = if owner == 0 {
            [12., 332., 12., 332.]
        } else {
            [308., 12., 12., 332.]
        };
        for (effect, x) in poses.iter().zip(expected) {
            let camera = Camera {
                x: 47.,
                y: -35.,
                zoom: 2.,
            };
            let (pos, scale) = effect.draw_transform(320., 207., camera);
            assert_eq!(scale, 0.5);
            assert_eq!(project_origin((320., 240.), 207., camera, pos), (x, 40.));
        }
    }
    tick(&mut m, &mut c, [0, 0]);
    assert_eq!(m.hidden_stage_layers(), [false, false]);
}

#[test]
fn redirected_zoom_and_oversized_pause_timers() {
    let f = Fixture::new(
        r#"
[Statedef 0]
type=S
movetype=I
physics=N
anim=0
[State 0, effect]
type=Explod
trigger1=time=0 && pos x < 0
anim=201
supermove=9999999999999999999999
supermovetime=9999999999
pausemovetime=9999999999
[State 0, cinematic]
type=Helper
trigger1=time=0 && pos x < 0
stateno=3300
supermovetime=9999999999
pausemovetime=9999999999
[Statedef 3300]
type=S
movetype=I
physics=N
anim=0
[State 3300, track]
type=Zoom
trigger1=1
scale=1.75
pos=enemy, pos x, enemy, pos y
"#,
        "",
    );
    let (mut m, mut c) = f.build_with(
        "[Begin Action 0]\n0,0,0,0,-1\n[Begin Action 201]\n0,1,0,0,-1",
        [1., 1.],
    );
    m.actors[0].position = [-50., 0.];
    m.actors[1].position = [70., -23.];
    tick(&mut m, &mut c, [0, 0]);
    assert_eq!(m.helpers().count(), 1);
    assert_eq!(m.explods().len(), 1);
    let z = m.script_zoom().unwrap();
    assert_eq!(z.scale, 1.75);
    assert_eq!(z.offset, [70., -23.]);
}

#[test]
fn cinematic_crossing_does_not_drag_enemy_explod_without_hurt_overlap() {
    let f = Fixture::new(
        r#"
[Size]
ground.front=15
ground.back=15
[Statedef 0]
type=S
physics=N
anim=0
ctrl=0
[State 0, impact]
type=Explod
trigger1=time=0 && pos x < 0
anim=201
postype=p2
pos=0,-50
bindtime=-1
"#,
        "",
    );
    for boxes in ["", "Clsn2: 1\nClsn2[0]=-1,-40,1,0\n"] {
        let air = format!("[Begin Action 0]\n{boxes}0,0,0,0,-1\n[Begin Action 201]\n0,1,0,0,-1");
        let (mut m, mut c) = f.build_with(&air, [1., 1.]);
        m.actors[0].position = [-10., 0.];
        m.actors[1].position = [0., 0.];
        m.actors[0].velocity[0] = 20.;
        tick(&mut m, &mut c, [0, 0]);
        assert_eq!(m.stats[0].push_ticks, 0);
        assert_eq!(m.actors[1].position, [0., 0.]);
        assert_eq!(m.explods()[0].position, [0., -50.]);
    }
}

#[test]
fn explod_remappal_is_private_and_evaluated_at_creation() {
    use custom_engine::{scene::StageBlend, sprite_file::Id};
    let f = Fixture::new(
        r#"
[Statedef 0]
type=S
physics=N
movetype=I
anim=0
[State 0, private]
type=Explod
trigger1=time=0
id=31
anim=201
ownpal=1
remappal=ifelse(time=0,42,9), 10+time
trans=sub
[State 0, inherited]
type=Explod
trigger1=time=0
id=32
anim=201
ownpal=0
remappal=42,11
[State 0, snapshot]
type=Explod
trigger1=time=0
id=33
anim=201
ownpal=1
remappal=-1,0
[State 0, second private]
type=Explod
trigger1=time=0
id=34
anim=201
ownpal=1
remappal=42,11
[State 0, modify]
type=ModifyExplod
trigger1=time=1
id=31
remappal=42,99
sprpriority=7
"#,
        "",
    );
    let (mut m, mut c) = f.build_with(
        "[Begin Action 0]\n0,0,0,0,-1\n[Begin Action 201]\n0,1,0,0,-1",
        [1., 1.],
    );
    for t in 0..2 {
        tick(&mut m, &mut c, [0, 0]);
        for owner in 0..2 {
            let fx = |id| {
                m.explods()
                    .iter()
                    .find(|x| x.owner == owner && x.id == id)
                    .unwrap()
            };
            assert_eq!(fx(31).remappal, Some(Id(42, 10)));
            assert_eq!(fx(31).blend, Some(StageBlend::Sub));
            assert_eq!(fx(32).remappal, None);
            assert_eq!(fx(33).remappal, None);
            assert_eq!(fx(34).remappal, Some(Id(42, 11)));
            if t == 1 {
                assert_eq!(fx(31).priority, 7);
            }
        }
    }
}

#[test]
fn standalone_palettes_follow_or_snapshot_and_trans_expires() {
    use custom_engine::{scene::StageBlend, sprite_file::Id};
    let f = Fixture::new(
        r#"
[Statedef 0]
anim=0
physics=N
[State 0, change]
type=RemapPal
trigger1=time<2
source=7100,0
dest=7100,palno+time
[State 0, follow]
type=Explod
trigger1=time=0
anim=201
id=1
ownpal=0
[State 0, snapshot]
type=Explod
trigger1=time=0
anim=201
id=2
ownpal=1
[State 0, override]
type=Trans
trigger1=time=0
trans=sub
[State 0, reset]
type=RemapPal
trigger1=time=2
source=-1,0
dest=-1,0
"#,
        "",
    );
    let (mut m, mut c) = f.build();
    m.actors[1].palette = 3;
    for t in 0..3 {
        tick(&mut m, &mut c, [0, 0]);
        assert_eq!(m.actors[0].draw_blend, (t == 0).then_some(StageBlend::Sub));
        assert_eq!(m.explods().len(), 4);
        for x in m.explods() {
            let start = if x.owner == 0 { 1 } else { 3 };
            let expected = if x.id == 2 {
                Some(Id(7100, start))
            } else if t == 2 {
                None
            } else {
                Some(Id(7100, start + t))
            };
            assert_eq!(x.mappings.lookup(Some(Id(7100, 0))), expected);
            assert_eq!(x.mappings.lookup(Some(Id(7101, 0))), None);
        }
    }
}

#[test]
#[ignore = "requires local King-HY and MYTH archives under CE_COMPAT_ROOT"]
fn local_king_myth_palette_traces() {
    use custom_engine::{
        scene::StageBlend,
        sprite_file::{Id, SpriteFile},
    };
    let root = PathBuf::from(std::env::var_os("CE_COMPAT_ROOT").unwrap());
    let (base, mut c) = roster_pair("chars/King-HY/King-HY.def");
    let mut king = LiveMatch::new_round(
        base.programs.clone(),
        [(-70., 0.), (70., 0.)],
        [1, -1],
        [1., 1.],
        [0, 0],
        [1, 2],
        RoundTiming::default(),
    );
    let mut file = SpriteFile::open(&root.join("chars/King-HY/King.sff")).unwrap();
    let colors = file.effect_palettes(|| false).unwrap();
    let mut seen = [false; 2];
    for _ in 0..180 {
        tick(&mut king, &mut c, [0, 0]);
        for x in king.explods().iter().filter(|x| x.action == 194) {
            let src = file.palette_source(file.find(Id(7400, 0)).unwrap());
            let d = Id(7100, 1 + x.owner as u16);
            assert_eq!(
                x.mappings.lookup(src),
                Some(d),
                "tick {}, source {src:?}",
                king.tick
            );
            assert_ne!(colors[&d], colors[&src.unwrap()]);
            seen[x.owner] = true;
        }
    }
    assert_eq!(seen, [true, true], "{:?}", king.diagnostics);
    let mut file = SpriteFile::open(&root.join("chars/MYTH/slender1.0.sff")).unwrap();
    let src = file.palette_source(file.find(Id(7038, 0)).unwrap());
    assert_eq!(src, Some(Id(0, 68)));
    let colors = file.effect_palettes(|| false).unwrap();
    assert_ne!(colors[&Id(11111, 0)], colors[&src.unwrap()]);
    for (button, state) in [('x', 1001), ('y', 1002)] {
        let (mut m, mut cmd) = roster_pair("chars/MYTH/MYTH.def");
        for _ in 0..15 {
            tick(&mut m, &mut cmd, [0, 0]);
        }
        player_input(&mut m, &mut cmd, 0, 1, 0);
        player_input(&mut m, &mut cmd, 1, 0, button_bit(button));
        let mut frames = 0;
        let mut projectile_frames = 0;
        for _ in 0..70 {
            tick(&mut m, &mut cmd, [0, 0]);
            for x in m
                .projectiles()
                .iter()
                .filter(|x| x.owner == 0 && x.id == 1000)
            {
                assert_eq!(x.action, if state == 1001 { 1001 } else { 1005 });
                assert_eq!(x.mappings.lookup(src), None);
                assert_eq!(x.priority, 10);
                assert!(x.age < 2);
                let frame = m.programs[0]
                    .action(x.action)
                    .unwrap()
                    .frame_at(x.frame_time);
                if state == 1001 {
                    assert!(frame.sprite.is_some());
                    assert!(matches!(frame.stage_blend, Some(StageBlend::Add(..))));
                } else {
                    assert!(frame.sprite.is_none());
                }
                projectile_frames += 1;
            }
            for h in m
                .helpers()
                .filter(|h| h.actor.state == state && h.actor.time > 0)
            {
                assert_eq!(h.actor.mappings.lookup(src), Some(Id(11111, 0)));
                assert_eq!(h.actor.draw_blend, Some(StageBlend::Sub));
                assert_eq!(m.actors[0].mappings.lookup(src), None);
                frames += 1;
            }
        }
        assert!(
            frames > 2 && projectile_frames > 2,
            "state {state}, helper frames {frames}, projectile frames {projectile_frames}, {:?}",
            m.diagnostics
        );
    }
}

#[test]
fn projectile_visuals_use_root_map_and_survive_emitter_independently() {
    use custom_engine::sprite_file::Id;
    let f = Fixture::new(
        r#"
[Statedef 0]
type=S
physics=N
anim=0
[State 0, spawn]
type=Helper
trigger1=time=0
id=100
stateno=100
ownpal=1
[State 0, change root map]
type=RemapPal
trigger1=time=2
source=0,68
dest=4,2
[Statedef 100]
type=S
physics=N
anim=0
[State 100, private map]
type=RemapPal
trigger1=time=0
source=0,68
dest=9,9
[State 100, shared projectile]
type=Projectile
trigger1=time=0
projid=7
projanim=200
projremovetime=3
velocity=2,0
projsprpriority=10
[State 100, private projectile]
type=Projectile
trigger1=time=0
projid=8
projanim=200
projremovetime=3
ownpal=1
[State 100, disappear]
type=DestroySelf
trigger1=time=1
"#,
        "",
    );
    let (mut m, mut c) = f.build();
    let mut seen = false;
    let mut changed = false;
    let mut starts = [None; 2];
    for _ in 0..10 {
        tick(&mut m, &mut c, [0, 0]);
        assert!(m.explods().is_empty());
        for x in m.projectiles() {
            seen = true;
            let source = Some(Id(0, 68));
            if x.id == 8 {
                assert_eq!(x.mappings.lookup(source), Some(Id(9, 9)));
            } else {
                assert_eq!(x.priority, 10);
                assert_eq!(
                    x.mappings.lookup(source),
                    m.actors[x.owner].mappings.lookup(source)
                );
                changed |= x.mappings.lookup(source) == Some(Id(4, 2));
                let start = *starts[x.owner].get_or_insert(x.position[0]);
                assert_eq!(
                    x.position[0],
                    start + 2. * f64::from(x.facing) * x.age as f64
                );
            }
        }
    }
    assert!(seen && changed, "{:?}", m.diagnostics);
    assert!(m.projectiles().is_empty());
}

const PROJECTILE_AIR: &str = r#"
[Begin Action 700]
Clsn1Default: 1
Clsn1[0] = -6,-30,6,-2
Clsn2Default: 1
Clsn2[0] = -6,-30,6,-2
-1,0,0,0,-1
[Begin Action 701]
0,0,0,0,3
[Begin Action 702]
0,0,0,0,4
"#;

fn projectile_fixture(extra: &str) -> (Fixture, String) {
    let f = guard_fixture("guardflag=MA", "");
    let cns = fs::read_to_string(f.0.join("test.cns")).unwrap();
    // The root deliberately has no attack boxes during projectile flight.
    let mut fields = std::collections::BTreeMap::new();
    for line in "projanim=700\nprojid=97\nprojremovetime=40\nprojhitanim=701\nprojcancelanim=702\nvelocity=5,0".lines().chain(extra.lines()) {
        let (key,value)=line.split_once('=').unwrap();
        fields.insert(key,value);
    }
    let fields = fields
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("\n");
    let cns = cns
        .replace("anim=200", "anim=0")
        .replace("type=HitDef", &format!("type=Projectile\n{fields}"));
    let cns = format!(
        "{cns}\n[Statedef -2]\n[State -2, count]\ntype=VarSet\ntrigger1=1\nv=20\nvalue=NumProjID(97)\n[State -2, time]\ntype=VarSet\ntrigger1=1\nv=21\nvalue=ProjContactTime(97)\n[State -2, confirm]\ntype=VarSet\ntrigger1=ProjHit97=1, <= 2\nv=22\nvalue=1\n[State -2, negative]\ntype=VarSet\ntrigger1=ProjHit97=0, <= 2\nv=23\nvalue=1\n[State -2, guard]\ntype=VarSet\ntrigger1=ProjGuarded97=1\nv=24\nvalue=1\n[State -2, cancel]\ntype=VarSet\ntrigger1=ProjCancelTime(97)=0\nv=25\nvalue=1"
    );
    fs::write(f.0.join("test.cns"), cns).unwrap();
    (
        f,
        format!("{COMBAT_AIR}\n{PROJECTILE_AIR}\n[Begin Action 140]\n0,0,0,0,2"),
    )
}

#[test]
fn projectile_hit_uses_blank_air_boxes_independent_owner_and_contact_queries() {
    let (f, air) = projectile_fixture("");
    let (mut m, mut c) = f.build_with(&air, [1., 1.]);
    m.set_combat(true);
    tick(&mut m, &mut c, [button_bit('a'), 0]);
    assert_eq!(m.projectiles().len(), 1);
    assert_eq!(m.actors[1].life, 1000);
    for _ in 0..15 {
        tick(&mut m, &mut c, [0, 0]);
    }
    assert_eq!(m.actors[1].life, 900, "{:?}", m.diagnostics);
    assert_eq!(m.actors[0].combat.pause, 0);
    assert_eq!(m.actors[0].combat.contact, 0);
    assert_eq!(m.actors[0].power, 75);
    assert_eq!(m.stats[0].hits, 1);
    assert_eq!(var(&m, 0, 22), 1);
    assert_eq!(var(&m, 0, 23), 1);
    assert_eq!(var(&m, 0, 20), 0);
    assert!(var(&m, 0, 21) > 0);
    assert_eq!(m.stats[0].errors, 0, "{:?}", m.diagnostics);
}

#[test]
fn oversized_projectile_priority_does_not_discard_controller() {
    let (f, air) = projectile_fixture("projpriority=999999999999999999999999");
    let (mut m, mut c) = f.build_with(&air, [1., 1.]);
    m.set_combat(true);
    tick(&mut m, &mut c, [button_bit('a'), 0]);
    assert_eq!(m.projectiles().len(), 1, "{:?}", m.diagnostics);
    // The underlying clash priority is distinct from the sprite priority.
    for _ in 0..15 {
        tick(&mut m, &mut c, [0, 0]);
    }
    assert_eq!(m.actors[1].life, 900, "{:?}", m.diagnostics);
    assert_eq!(m.stats[0].errors, 0, "{:?}", m.diagnostics);
}

#[test]
fn projectile_guard_uses_guard_damage_and_distinct_event() {
    let (f, air) = projectile_fixture("");
    let (mut m, mut c) = f.build_with(&air, [1., 1.]);
    m.set_combat(true);
    guard_tick(&mut m, &mut c, true, 1, 0);
    for _ in 0..15 {
        guard_tick(&mut m, &mut c, false, 1, 0);
    }
    assert_eq!(m.actors[1].life, 993, "{:?}", m.diagnostics);
    assert_eq!(m.stats[0].blocks, 1);
    assert_eq!(m.stats[0].hits, 0);
    assert_eq!(m.actors[0].power, 12);
    assert_eq!(var(&m, 0, 24), 1);
    assert_eq!(var(&m, 0, 22), 0);
}

#[test]
fn projectile_clash_equal_or_stronger_priority_and_cancel_time() {
    for priorities in ["3", "ifelse(teamside=1,3,1)"] {
        let (f, air) = projectile_fixture(&format!("projpriority={priorities}"));
        let (mut m, mut c) = f.build_with(&air, [1., 1.]);
        m.set_combat(true);
        tick(&mut m, &mut c, [button_bit('a'), button_bit('a')]);
        for _ in 0..5 {
            tick(&mut m, &mut c, [0, 0]);
        }
        assert!(
            m.projectiles()
                .iter()
                .any(|x| x.owner == 1 && x.action == 702),
            "{:?}",
            m.diagnostics
        );
        assert_eq!(
            m.projectiles()
                .iter()
                .any(|x| x.owner == 0 && x.action == 702),
            priorities == "3"
        );
        for _ in 0..15 {
            tick(&mut m, &mut c, [0, 0]);
        }
        assert_eq!(var(&m, 1, 25), 1);
        assert_eq!(var(&m, 0, 25), i32::from(priorities == "3"));
        assert_eq!(m.actors[0].life, 1000);
        assert_eq!(m.actors[1].life, if priorities == "3" { 1000 } else { 900 });
    }
}

#[test]
fn projectile_multihit_and_removal_without_contact() {
    let (f, air) =
        projectile_fixture("projhits=2\nprojmisstime=3\nprojremove=0\nvelocity=0,0\noffset=40,0");
    let (mut m, mut c) = f.build_with(&air, [1., 1.]);
    m.set_combat(true);
    tick(&mut m, &mut c, [button_bit('a'), 0]);
    for _ in 0..12 {
        tick(&mut m, &mut c, [0, 0]);
    }
    assert_eq!(m.actors[1].life, 800, "{:?}", m.diagnostics);
    assert_eq!(m.stats[0].hits, 2);
    assert!(m.projectiles().iter().any(|x| x.action == 700));
    for _ in 0..40 {
        tick(&mut m, &mut c, [0, 0]);
    }
    assert!(m.projectiles().is_empty());

    let (f, air) = projectile_fixture("offset=0,-300\nprojremovetime=3\nprojremanim=701");
    let (mut m, mut c) = f.build_with(&air, [1., 1.]);
    m.set_combat(true);
    tick(&mut m, &mut c, [button_bit('a'), 0]);
    for _ in 0..3 {
        tick(&mut m, &mut c, [0, 0]);
    }
    assert!(m.projectiles().iter().any(|x| x.action == 701));
    for _ in 0..8 {
        tick(&mut m, &mut c, [0, 0]);
    }
    assert_eq!(m.actors[1].life, 1000);
    assert!(m.projectiles().is_empty());
}

#[test]
#[ignore = "requires the supplied MYTH archive under CE_COMPAT_ROOT"]
fn local_myth_projectile_hits_custom_victim_state() {
    for (button, victim_state) in [('x', 1012), ('y', 1013)] {
        let (myth, commands) = roster_pair("chars/MYTH/MYTH.def");
        let f = Fixture::new(COMBAT_CNS, COMBAT_COMMON);
        let (dummy, dummy_commands) = f.build_with(COMBAT_AIR, [1., 1.]);
        let mut m = LiveMatch::new(
            [myth.programs[0].clone(), dummy.programs[0].clone()],
            [(-80., 0.), (80., 0.)],
            [1, -1],
            [1., 1.],
            [0, 0],
        );
        let [myth_command, _] = commands;
        let [dummy_command, _] = dummy_commands;
        let mut c = [myth_command, dummy_command];
        m.set_combat(true);
        for _ in 0..15 {
            tick(&mut m, &mut c, [0, 0]);
        }
        player_input(&mut m, &mut c, 0, 1, 0);
        player_input(&mut m, &mut c, 1, 0, button_bit(button));
        let mut hit = false;
        for _ in 0..100 {
            tick(&mut m, &mut c, [0, 0]);
            if m.actors[0]
                .combat
                .projectile_event
                .is_some_and(|event| event.id == 1000 && event.kind == 2)
                && m.actors[1].state == victim_state
            {
                assert!(m.actors[1].life < 1000);
                assert_eq!(m.actors[1].state_owner, 0);
                hit = true;
                break;
            }
        }
        assert!(
            hit,
            "MYTH {button} failed: defender state {}, life {}, {:?}",
            m.actors[1].state, m.actors[1].life, m.diagnostics
        );
    }
}

#[test]
#[ignore = "requires authorized King-HY files under CE_COMPAT_ROOT"]
fn local_king_projectile_air_and_ground_contact() {
    for airborne in [true, false] {
        let (king, commands) = roster_pair("chars/King-HY/King-HY.def");
        let f = Fixture::new(COMBAT_CNS, COMBAT_COMMON);
        let (dummy, dummy_commands) = f.build_with(COMBAT_AIR, [1., 1.]);
        let mut m = LiveMatch::new(
            [king.programs[0].clone(), dummy.programs[0].clone()],
            [(-80., 0.), (70., if airborne { -45. } else { 0. })],
            [1, -1],
            [1., 1.],
            [0, 0],
        );
        let [king_command, _] = commands;
        let [dummy_command, _] = dummy_commands;
        let mut c = [king_command, dummy_command];
        m.set_combat(true);
        for _ in 0..15 {
            tick(&mut m, &mut c, [0, 0]);
        }
        if airborne {
            m.actors[1].state_type = 'a';
            m.actors[1].position[1] = -45.;
        }
        player_input(&mut m, &mut c, 0, 1, 0);
        player_input(&mut m, &mut c, 1, 0, button_bit('x'));
        let expected = if airborne { 1011 } else { 1010 };
        let mut contact = false;
        let mut effect = false;
        for _ in 0..100 {
            tick(&mut m, &mut c, [0, 0]);
            contact |= m.actors[1].state == expected;
            effect |= m.explods().iter().any(|e| e.action == 1020 && e.ontop);
            if contact && effect {
                break;
            }
        }
        assert!(
            contact && effect,
            "air={airborne} contact={contact} effect={effect}, states={:?}, life={}, diagnostics={:?}",
            m.actors.each_ref().map(|a| a.state),
            m.actors[1].life,
            m.diagnostics
        );
    }
}

#[test]
fn throw_turn_uses_final_attack_direction_for_both_slots() {
    for (p1, gets, p2, expected_att, expected_def) in [
        (-1, 0, 1, -1, 1),
        (-1, 0, -1, -1, -1),
        (-1, 0, 0, -1, -1),
        (1, 0, 1, 1, -1),
        (1, 1, 1, -1, 1),
    ] {
        let cns = COMBAT_CNS.replace(
            "attr=S,NA\ndamage=100,0\npausetime=3,4",
            &format!("attr=S,NT\ndamage=45,0\npausetime=0,0\np1stateno=801\np2stateno=803\np1facing={p1}\np1getp2facing={gets}\np2facing={p2}"),
        ) + "\n[Statedef 801]\ntype=S\nmovetype=A\nphysics=N\nctrl=0\n[Statedef 803]\ntype=S\nmovetype=H\nphysics=N\nctrl=0\n";
        let f = Fixture::new(&cns, COMBAT_COMMON);
        for i in 0..2 {
            let (mut m, mut c) = f.build_with(COMBAT_AIR, [1., 1.]);
            m.set_combat(true);
            let dir = m.actors[i].facing;
            let mut keys = [0, 0];
            keys[i] = button_bit('a');
            tick(&mut m, &mut c, keys);
            assert_eq!(m.actors[1 - i].state, 803);
            assert_eq!(m.actors[i].facing, expected_att * dir);
            assert_eq!(m.actors[1 - i].facing, expected_def * dir);
        }
    }
}

#[test]
fn two_tick_projectile_reaches_airborne_custom_state_on_last_movement_sample() {
    let (f, air) = projectile_fixture(
        "velocity=17,0\nprojremovetime=2\nhitflag=MAF\np2stateno=ifelse(p2statetype=A,803,804)",
    );
    let path = f.0.join("test.cns");
    let mut cns = fs::read_to_string(&path).unwrap();
    cns.push_str("\n[Statedef 803]\ntype=A\nmovetype=H\nphysics=N\nctrl=0\n[Statedef 804]\ntype=S\nmovetype=H\nphysics=N\nctrl=0\n");
    fs::write(path, cns).unwrap();
    for i in 0..2 {
        let (mut m, mut c) = f.build_with(&air, [1., 1.]);
        m.set_combat(true);
        m.actors[1 - i].state_type = 'a';
        m.actors[1 - i].position[1] = -10.;
        let mut keys = [0, 0];
        keys[i] = button_bit('a');
        tick(&mut m, &mut c, keys);
        assert_eq!(m.actors[1 - i].life, 1000);
        tick(&mut m, &mut c, [0, 0]);
        assert_eq!(m.actors[1 - i].state, 803, "{:?}", m.diagnostics);
        assert_eq!(m.actors[1 - i].state_owner, i);
        assert_eq!(m.actors[1 - i].life, 900);
    }
}

#[test]
fn missing_statedef_animation_does_not_skip_time_zero_effect() {
    let f = Fixture::new(
        r#"
[Statedef 0]
anim=0
ctrl=1
physics=N
[Statedef 200]
anim=999
ctrl=0
physics=N
[State 200, impact]
type=Explod
trigger1=time=0
anim=0
ontop=1
removetime=4
[State 200, test]
type=VarSet
trigger1=time=0
v=5
value=9
"#,
        "",
    );
    let (mut m, mut c) = f.build();
    tick(&mut m, &mut c, [button_bit('a'), 0]);
    assert_eq!(m.actors[0].state, 200);
    assert_eq!(m.actors[0].anim, 0);
    assert_eq!(var(&m, 0, 5), 9);
    assert!(m.explods().iter().any(|x| x.ontop));
    assert!(
        m.diagnostics
            .iter()
            .any(|x| x.contains("unknown AIR action 999"))
    );
}

#[test]
#[ignore = "requires supplied Good-Man character under CE_COMPAT_ROOT"]
fn local_good_man_projectile_variants() {
    for button in ['x', 'y', 'b', 'z', 'c'] {
        let (good, commands) =
            roster_pair("chars/Good-Man-CKOFM/Good-Man-CKOFM/Good-Man-CKOFM.def");
        let f = Fixture::new(COMBAT_CNS, COMBAT_COMMON);
        let (dummy, dummy_commands) = f.build_with(
            &COMBAT_AIR.replace("-12,-35,12,0", "-12,-120,12,0"),
            [1., 1.],
        );
        let mut m = LiveMatch::new(
            [good.programs[0].clone(), dummy.programs[0].clone()],
            [
                (-100., 0.),
                (
                    if matches!(button, 'z' | 'c') {
                        -50.
                    } else {
                        50.
                    },
                    0.,
                ),
            ],
            [1, -1],
            [1., 1.],
            [0, 0],
        );
        let [good_cmd, _] = commands;
        let [dummy_cmd, _] = dummy_commands;
        let mut c = [good_cmd, dummy_cmd];
        m.set_combat(true);
        for _ in 0..15 {
            tick(&mut m, &mut c, [0, 0]);
        }
        player_input(&mut m, &mut c, 0, 1, 0);
        if matches!(button, 'x' | 'y') {
            player_input(&mut m, &mut c, 1, 1, 0);
            player_input(&mut m, &mut c, 1, 0, 0);
            player_input(&mut m, &mut c, 0, 0, button_bit(button));
        } else {
            player_input(&mut m, &mut c, if button == 'c' { -1 } else { 1 }, 0, 0);
            player_input(&mut m, &mut c, 0, 0, button_bit(button));
        }
        let start = m.actors[0].state;
        let mut ids = std::collections::BTreeSet::new();
        let mut states = std::collections::BTreeSet::new();
        let mut effects = std::collections::BTreeSet::new();
        for _ in 0..160 {
            tick(&mut m, &mut c, [0, 0]);
            ids.extend(m.projectiles().iter().map(|p| p.id));
            states.insert(m.actors[1].state);
            effects.extend(m.explods().iter().map(|p| p.action));
        }
        let (expected_start, projectile, victim) = match button {
            'x' => (1000, 1002, 1020),
            'y' => (1002, 1002, 1020),
            'b' => (1400, 1400, 1410),
            'z' => (1500, 1502, 1510),
            'c' => (1250, 1256, 1256),
            _ => unreachable!(),
        };
        assert_eq!(start, expected_start, "button {button}");
        assert!(ids.contains(&projectile), "button {button}: {ids:?}");
        assert!(states.contains(&victim), "button {button}: {states:?}");
        assert!(m.actors[1].life < 1000, "button {button}");
        if matches!(button, 'x' | 'y') {
            assert!(
                effects.contains(&8002),
                "button {button}: trail {effects:?}"
            );
            assert!(
                effects.contains(&6002),
                "button {button}: impact {effects:?}"
            );
        }
        println!(
            "button {button}: projectile {projectile}, victim {victim}, life {}",
            m.actors[1].life
        );
    }
}

#[test]
fn varrandom_ranges_and_helper_screenbound_are_deterministic() {
    let cns = r#"
[Statedef 0]
type=S
physics=N
anim=0
[State 0, spawn]
type=Helper
trigger1=time=0 && teamside=1
id=7
stateno=700
[Statedef 700]
type=A
physics=N
anim=0
[State 700, equal range]
type=VarRandom
trigger1=time=0
v=0
range=7,7
[State 700, reverse range]
type=VarRandom
trigger1=time=0
v=1
range=10,2
[State 700, single]
type=VarRandom
trigger1=time=0
v=2
range=-5
[State 700, full span]
type=VarRandom
trigger1=time=0
v=3
range=-2147483648,2147483647
[State 700, speed]
type=VelSet
trigger1=time=0
x=var(0)
[State 700, bounds]
type=ScreenBound
trigger1=1
value=1
[State 700, bounce]
type=VelMul
trigger1=vel x>0 && frontedgedist<3
trigger2=vel x<0 && backedgedist<3
x=-1
"#;
    let f = Fixture::new(cns, "");
    let mut traces = Vec::new();
    for _ in 0..2 {
        let (mut m, mut c) = f.build();
        m.set_gameplay_edges((-60., 60.));
        let mut trace = Vec::new();
        for _ in 0..60 {
            tick(&mut m, &mut c, [0, 0]);
            let h = m.helpers().find(|h| h.id == 7).unwrap();
            let v = |i| h.actor.vars.read("var", i).unwrap().integer().unwrap();
            assert_eq!(v(0), 7);
            assert!((2..=10).contains(&v(1)));
            assert!((-5..=0).contains(&v(2)));
            assert!((-60.0..=60.0).contains(&h.actor.position[0]));
            trace.push((h.actor.position[0], h.actor.velocity[0], v(3)));
        }
        assert!(trace.iter().any(|(_, v, _)| *v < 0.));
        assert_eq!(m.helper_stats.errors, 0, "{:?}", m.diagnostics);
        traces.push(trace);
    }
    assert_eq!(traces[0], traces[1]);
}

#[test]
fn authored_hitdef_palfx_applies_only_on_hit_and_expires() {
    let source=COMBAT_CNS.replace("damage=100,0","damage=100,0\npalfx.time=8\npalfx.add=0,-200,-200\npalfx.mul=256,256,256\npalfx.invertall=1\npalfx.color=0");
    let f = Fixture::new(&source, COMBAT_COMMON);
    let (mut m, mut c) = f.build_with(COMBAT_AIR, [1., 1.]);
    m.set_combat(true);
    assert_eq!(m.actors[1].palette_effect(), Default::default());
    tick(&mut m, &mut c, [button_bit('a'), 0]);
    let mut seen = false;
    for _ in 0..40 {
        tick(&mut m, &mut c, [0, 0]);
        let fx = m.actors[1].palette_effect();
        if fx.invert {
            assert_eq!(fx.add, [0, -200, -200]);
            assert_eq!(fx.color, 0);
            seen = true;
        }
        assert_eq!(m.actors[0].palette_effect(), Default::default());
    }
    assert!(seen);
    assert_eq!(m.actors[1].palette_effect(), Default::default());
}

#[test]
#[ignore = "requires supplied Exile Haiaosi character under CE_COMPAT_ROOT"]
fn local_exile_orb_and_kick() {
    for (button, special) in [('c', true), ('b', false), ('a', true), ('b', true)] {
        let (exile, commands) = roster_pair("chars/Exile Haiaosi-CKOFM/Exile Haiaosi-CKOFM.def");
        let f = Fixture::new(COMBAT_CNS, COMBAT_COMMON);
        let (dummy, dummy_commands) = f.build_with(
            &COMBAT_AIR.replace("-12,-35,12,0", "-12,-120,12,0"),
            [1., 1.],
        );
        let mirror = button == 'b' && !special;
        let mut m = LiveMatch::new(
            [
                exile.programs[0].clone(),
                if mirror {
                    exile.programs[1].clone()
                } else {
                    dummy.programs[0].clone()
                },
            ],
            [(-75., 0.), (if button == 'c' { 75. } else { -35. }, 0.)],
            [1, -1],
            [1., 1.],
            [0, 0],
        );
        let [a, mirror_cmd] = commands;
        let [dummy_cmd, _] = dummy_commands;
        let mut c = [a, if mirror { mirror_cmd } else { dummy_cmd }];
        m.set_combat(true);
        m.set_stage_bounds((-160., 160.));
        m.set_gameplay_edges((-160., 160.));
        for _ in 0..15 {
            tick(&mut m, &mut c, [0, 0]);
        }
        if special {
            player_input(&mut m, &mut c, 0, 1, 0);
            player_input(&mut m, &mut c, 1, 0, 0);
        }
        player_input(&mut m, &mut c, 0, 0, button_bit(button));
        let start = m.actors[0].state;
        let mut states = std::collections::BTreeSet::new();
        let mut victim = std::collections::BTreeSet::new();
        let mut seen = std::collections::BTreeSet::new();
        let mut effects = std::collections::BTreeSet::new();
        let mut orb_vels = Vec::new();
        let mut damage = Vec::new();
        let mut victim_fx = false;
        for t in 0..360 {
            let before = m.actors[1].life;
            tick(&mut m, &mut c, [0, 0]);
            states.insert(m.actors[0].state);
            victim.insert(m.actors[1].state);
            seen.extend(m.helpers().map(|h| h.actor.state));
            effects.extend(m.explods().iter().map(|x| x.action));
            if let Some(h) = m.helpers().find(|h| h.id == 1901) {
                if t % 10 == 0 {
                    orb_vels.push((t, h.actor.position, h.actor.velocity));
                }
            }
            victim_fx |= m.actors[1].palette_effect().invert;
            if m.actors[1].life != before {
                damage.push((
                    t,
                    m.actors[0].state,
                    m.actors[1].state,
                    before - m.actors[1].life,
                ));
            }
        }
        if button == 'c' {
            assert_eq!(start, 1900);
            assert!(seen.contains(&1901));
            assert!(orb_vels.iter().any(|(_, _, v)| v[0] > 0.));
            assert!(orb_vels.iter().any(|(_, _, v)| v[0] < 0.));
            assert!(
                orb_vels
                    .iter()
                    .all(|(_, p, _)| (-160.0..=160.0).contains(&p[0]))
            );
            assert!(seen.contains(&1902), "orb did not activate: {seen:?}");
            assert!(!damage.is_empty(), "orb did not hit: {victim:?}");
        } else if mirror {
            assert_eq!(start, 250);
            assert_eq!(damage.len(), 2, "{damage:?}");
            assert!(victim_fx);
            assert!(effects.contains(&251));
        } else {
            assert_eq!(start, if button == 'a' { 1500 } else { 1600 });
            assert!(!damage.is_empty());
        }
        println!(
            "button {button}, special {special}, start {start}, states {states:?}, victim {victim:?}, helpers {seen:?}, damage {damage:?}, victim fx {victim_fx}"
        );
    }
}

#[test]
fn helper_hitdef_credits_the_helper_not_its_root() {
    let source = format!(
        "{COMBAT_CNS}\n{}",
        r#"
[Statedef 200]
type=S
movetype=A
physics=N
anim=200
ctrl=0
[State 200, helper]
type=Helper
trigger1=time=0
id=700
stateno=700
pos=30,0
[Statedef 700]
type=S
movetype=A
physics=N
anim=200
[State 700, contact]
type=HitDef
trigger1=time=0
attr=S,NA
damage=30
pausetime=3,4
getpower=25
p2stateno=710
[State 700, confirm]
type=VarSet
trigger1=MoveHit=1 && NumTarget=1
v=3
value=1
[Statedef 710]
type=S
movetype=H
physics=N
anim=0
ctrl=0
"#
    );
    // Only the replacement state definition should be present.
    let source = source.replacen(
        COMBAT_CNS,
        COMBAT_CNS.split("[Statedef 200]").next().unwrap(),
        1,
    );
    let f = Fixture::new(&source, COMBAT_COMMON);
    let (mut m, mut c) = f.build_with(COMBAT_AIR, [1., 1.]);
    m.set_combat(true);
    tick(&mut m, &mut c, [button_bit('a'), 0]);
    assert_eq!(m.actors[1].life, 970);
    assert_eq!(m.actors[1].state, 710);
    assert_eq!(m.actors[0].combat.contact, 0);
    assert_eq!(m.actors[0].combat.pause, 0);
    assert_eq!(m.actors[0].power, 25);
    let h = m.helpers().next().unwrap();
    assert_eq!(h.actor.combat.pause, 3);
    assert_eq!(h.actor.combat.hits, 1);
    let t = h.actor.time;
    for _ in 0..3 {
        tick(&mut m, &mut c, [0, 0]);
        assert_eq!(m.helpers().next().unwrap().actor.time, t);
    }
    tick(&mut m, &mut c, [0, 0]);
    assert_eq!(
        m.helpers()
            .next()
            .unwrap()
            .actor
            .vars
            .read("var", 3)
            .unwrap()
            .integer()
            .unwrap(),
        1
    );
    assert_eq!(m.actors[1].life, 970);
}

#[test]
#[ignore = "requires supplied Good-Man character under CE_COMPAT_ROOT"]
fn local_good_man_helper_attacks() {
    for (state, button, direction, helper, reaction) in [
        (1200, 'y', -1, 1201, 35),
        (1300, 'a', 1, 1301, 1310),
        (1700, 'a', -1, 1701, 1710),
    ] {
        let (good, commands) =
            roster_pair("chars/Good-Man-CKOFM/Good-Man-CKOFM/Good-Man-CKOFM.def");
        let source = if state == 1200 {
            COMBAT_CNS.replace("type=S\nmovetype=I", "type=L\nmovetype=H")
        } else {
            COMBAT_CNS.to_string()
        };
        let f = Fixture::new(
            &format!("[Size]\nground.front=20\nground.back=20\n{source}"),
            &format!("{COMBAT_COMMON}\n[Statedef 35]\ntype=A\nmovetype=H\nphysics=N\nanim=0"),
        );
        let (dummy, dummy_commands) = f.build_with(
            &COMBAT_AIR.replace("-12,-35,12,0", "-20,-130,20,10"),
            [1., 1.],
        );
        let mut m = LiveMatch::new(
            [good.programs[0].clone(), dummy.programs[0].clone()],
            [(-40., 0.), (20., 0.)],
            [1, -1],
            [1., 1.],
            [0, 0],
        );
        let [a, _] = commands;
        let [b, _] = dummy_commands;
        let mut c = [a, b];
        m.set_combat(true);
        for _ in 0..15 {
            tick(&mut m, &mut c, [0, 0]);
        }
        player_input(&mut m, &mut c, 0, 1, 0);
        player_input(&mut m, &mut c, direction, 0, 0);
        player_input(&mut m, &mut c, 0, 0, button_bit(button));
        assert_eq!(m.actors[0].state, state);
        let mut contacts = 0;
        let mut states = std::collections::BTreeSet::new();
        for _ in 0..220 {
            tick(&mut m, &mut c, [0, 0]);
            states.insert(m.actors[1].state);
            if let Some(h) = m.helpers().find(|h| h.id == helper) {
                contacts = contacts.max(h.actor.combat.hits);
            }
        }
        println!(
            "state {state}: contacts {contacts}, victim states {states:?}, HP {}, diagnostics {:?}",
            m.actors[1].life, m.diagnostics
        );
        assert!(contacts > 0, "state {state}");
        assert!(states.contains(&reaction), "state {state}: {states:?}");
    }
}

#[test]
fn corner_push_uses_independent_world_recoil_and_only_starts_at_edge() {
    let f = Fixture::new(
        &COMBAT_CNS.replace("damage=100,0", "damage=100,0\nground.cornerpush.veloff=-5"),
        COMBAT_COMMON,
    );
    for slot in 0..2 {
        for corner in [false, true] {
            let (mut m, mut c) = f.build_with(COMBAT_AIR, [1., 1.]);
            let dir = if slot == 0 { 1. } else { -1. };
            m.set_combat(true);
            m.set_stage_bounds((-100., 100.));
            m.set_gameplay_edges((-100., 100.));
            m.actors[slot].position[0] = dir * if corner { 60. } else { -20. };
            m.actors[1 - slot].position[0] = dir * if corner { 100. } else { 20. };
            let x = m.actors[slot].position[0];
            let mut buttons = [0, 0];
            buttons[slot] = button_bit('a');
            tick(&mut m, &mut c, buttons);
            assert_eq!(m.actors[1 - slot].life, 900);
            for _ in 0..4 {
                tick(&mut m, &mut c, [0, 0]);
            }
            assert!(
                (m.actors[slot].position[0] - x + if corner { 5. * dir } else { 0. }).abs() < 0.01
            );
            assert_eq!(m.actors[slot].velocity[0], 0.);
        }
    }
}
