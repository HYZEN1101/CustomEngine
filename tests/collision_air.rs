use custom_engine::{catalog::Def, scene::animations};

#[test]
fn defaults_overrides_blanks_loops_flips_and_holds() {
    let actions = animations(&Def::parse(
        r#"
[Begin Action 0]
Clsn2Default: 2
Clsn2[1] = 6,7,-6,-7
Clsn2[0] = -10,-20,10,0
0,0,0,0,2
LoopStart
Clsn1: 1
Clsn1[0] = 0,-4,10,2
Clsn2: 0
0,1,15,17,2,HV
-1,-1,0,0,1
[Begin Action 1]
Clsn2Default: 1
Clsn2[0] = -1,-2,3,4
0,0,0,0,0
Clsn2: 1
Clsn2[0] = -2,-4,6,8
0,0,0,0,-1
Clsn2: 0
0,0,0,0,5
[Begin Action 0]
1,1,0,0,9
"#,
    ));
    let a = &actions[&0];
    let normal = a.collision_at(0).unwrap();
    assert_eq!(normal.hurt.len(), 2);
    assert_eq!(normal.hurt[1].left, -6);
    assert_eq!(normal.hurt[1].top, -7);
    assert!(normal.attack.is_empty());
    let strike = a.collision_at(2).unwrap();
    assert!(strike.hurt.is_empty());
    assert_eq!(strike.attack.len(), 1);
    let frame = a.frame_at(2);
    let b = strike.attack[0].project((100., 50.), (2., 3.), (frame.flip_x, frame.flip_y));
    assert_eq!((b.left, b.top, b.right, b.bottom), (80., 44., 100., 62.));
    assert!(a.frame_at(4).sprite.is_none());
    assert_eq!(
        a.collision_at(4).unwrap().hurt.as_ref(),
        normal.hurt.as_ref()
    );
    assert!(a.collision_at(4).unwrap().attack.is_empty());
    assert!(std::sync::Arc::ptr_eq(
        &normal.hurt,
        &a.collision_at(4).unwrap().hurt
    ));
    assert_eq!(
        a.collision_at(5).unwrap().attack.as_ref(),
        strike.attack.as_ref()
    );
    let hold = &actions[&1];
    assert_eq!(hold.frames.len(), 2);
    assert_eq!(hold.collision_at(10000).unwrap().hurt[0].right, 6);
}

#[test]
fn malformed_and_unbounded_box_declarations_cannot_invent_geometry() {
    let actions = animations(&Def::parse(
        r#"
[Begin Action 0]
Clsn2Default: 1
Clsn2[99] = -5,-5,5,5
Clsn2[0] = broken
0,0,0,0,1
Clsn1: 9999999999999
Clsn1[0] = -9,-9,9,9
0,0,0,0,1
Clsn2: 2
Clsn2[0] = -100000000,-100000000,100000000,100000000
Clsn2[1] = 1,2,3,4,5
0,0,0,0,1
"#,
    ));
    let a = &actions[&0];
    assert!(a.collision_at(0).unwrap().hurt.is_empty());
    assert!(a.collision_at(1).unwrap().attack.is_empty());
    let c = &a.collision_at(2).unwrap().hurt;
    assert_eq!(c.len(), 1);
    assert_eq!(c[0].left, -32768);
    assert_eq!(c[0].right, 32767);
}
