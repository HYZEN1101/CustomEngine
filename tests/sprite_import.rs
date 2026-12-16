use custom_engine::{
    preview_data::{self, Kind},
    sprite_file::{Id, ImageData, SpriteFile},
};
use std::{
    fs,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "custom-engine-sprites-{}-{unique}",
            std::process::id()
        ));
        fs::create_dir_all(path.join("chars/original")).unwrap();
        fs::create_dir_all(path.join("stages")).unwrap();
        Self(path)
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn put32(b: &mut [u8], i: usize, v: u32) {
    b[i..i + 4].copy_from_slice(&v.to_le_bytes());
}
fn put16(b: &mut [u8], i: usize, v: u16) {
    b[i..i + 2].copy_from_slice(&v.to_le_bytes());
}

fn original_v1() -> Vec<u8> {
    let mut pcx = vec![0; 128];
    pcx[0] = 10;
    pcx[1] = 5;
    pcx[2] = 1;
    pcx[3] = 8;
    put16(&mut pcx, 8, 1);
    pcx[65] = 1;
    put16(&mut pcx, 66, 2);
    pcx.extend([0, 1, 12]);
    let mut palette = vec![0; 768];
    palette[3..6].copy_from_slice(&[75, 210, 190]);
    pcx.extend(palette);
    let link_at = 544 + pcx.len();
    let mut b = vec![0; link_at + 32];
    b[..12].copy_from_slice(b"ElecbyteSpr\0");
    b[13] = 1;
    b[15] = 1;
    put32(&mut b, 16, 1);
    put32(&mut b, 20, 2);
    put32(&mut b, 24, 512);
    put32(&mut b, 28, 32);
    put32(&mut b, 512, link_at as u32);
    put32(&mut b, 516, pcx.len() as u32);
    put16(&mut b, 524, 9000);
    b[544..link_at].copy_from_slice(&pcx);
    put16(&mut b, link_at + 12, 9000);
    put16(&mut b, link_at + 14, 1);
    // Zero length points to first sprite, including its palette.
    b
}
fn original_v2() -> Vec<u8> {
    // One LZ5 sprite with five pixels of palette index 2.
    let packed = [5, 0, 0, 0, 2, 0x22, 3, 0];
    let mut b = vec![0; 112 + 12 + packed.len()];
    let total = b.len() as u32;
    b[..12].copy_from_slice(b"ElecbyteSpr\0");
    b[13] = 1;
    b[15] = 2;
    for (i, v) in [
        (36, 68),
        (40, 1),
        (44, 96),
        (48, 1),
        (52, 112),
        (56, 12 + packed.len() as u32),
        (60, total),
    ] {
        put32(&mut b, i, v);
    }
    put16(&mut b, 68, 9000);
    put16(&mut b, 70, 1);
    put16(&mut b, 72, 5);
    put16(&mut b, 74, 1);
    b[82] = 4;
    b[83] = 8;
    put32(&mut b, 84, 12);
    put32(&mut b, 88, packed.len() as u32);
    put16(&mut b, 100, 3);
    put32(&mut b, 108, 12);
    b[112..124].copy_from_slice(&[0, 0, 0, 0, 0, 0, 0, 255, 75, 210, 190, 255]);
    b[124..].copy_from_slice(&packed);
    b
}
#[test]
fn v1_link_preserves_original_pixels_and_palette() {
    let fixture = Fixture::new();
    let path = fixture.0.join("chars/original/hero.sff");
    fs::write(&path, original_v1()).unwrap();
    let mut file = SpriteFile::open(&path).unwrap();
    assert_eq!(file.count(), 2);
    let index = file.find(Id(9000, 1)).unwrap();
    let image = file.decode(index).unwrap();
    assert_eq!((image.width, image.height), (2, 1));
    let ImageData::Indexed(pixels, palette) = image.data else {
        panic!("expected PCX");
    };
    assert_eq!(pixels, [0, 1]);
    assert_eq!(palette[0][3], 0);
    assert_eq!(palette[1], [75, 210, 190, 255]);
}
#[test]
fn v2_lazy_directory_lz5_decodes_selected_payload() {
    let fixture = Fixture::new();
    let path = fixture.0.join("chars/original/hero.sff");
    fs::write(&path, original_v2()).unwrap();
    let mut file = SpriteFile::open(&path).unwrap();
    let index = file.find(Id(9000, 1)).unwrap();
    let image = file.decode(index).unwrap();
    assert_eq!((image.width, image.height), (5, 1));
    let ImageData::Indexed(pixels, palette) = image.data else {
        panic!("expected LZ5");
    };
    assert_eq!(pixels, [2; 5]);
    assert_eq!(palette[2], [75, 210, 190, 255]);
}
#[test]
fn character_and_stage_preview_paths_are_root_constrained() {
    let fixture = Fixture::new();
    let hero = fixture.0.join("chars/original/hero.def");
    fs::write(
        &hero,
        "[Info]\nname=Original Hero\ndisplayname=Visible Hero\n[Files]\nsprite=hero.sff",
    )
    .unwrap();
    fs::write(hero.with_extension("sff"), original_v1()).unwrap();
    let loaded = preview_data::load(&fixture.0, &hero, Kind::Large);
    assert_eq!(loaded.name, "Visible Hero");
    assert!(loaded.image.is_ok());
    let stage = fixture.0.join("stages/arena.def");
    fs::write(&stage,"[Info]\nname=Original Arena\n[BGDef]\nspr=stages/arena.sff\n[BG 0]\ntype=normal\nspriteno=9000,1").unwrap();
    fs::write(stage.with_extension("sff"), original_v2()).unwrap();
    let loaded = preview_data::load(&fixture.0, &stage, Kind::Stage);
    assert_eq!(loaded.name, "Original Arena");
    assert!(loaded.image.is_ok());
    fs::write(&hero, "[Files]\nsprite=../../outside.sff").unwrap();
    assert!(
        preview_data::load(&fixture.0, &hero, Kind::Small)
            .image
            .is_err()
    );
}
#[test]
fn invalid_v1_next_offset_and_v2_data_range_are_rejected() {
    let fixture = Fixture::new();
    let path = fixture.0.join("chars/original/hero.sff");
    let mut b = original_v1();
    put32(&mut b, 512, 512);
    fs::write(&path, &b).unwrap();
    assert!(SpriteFile::open(&path).is_err());
    let mut b = original_v2();
    put32(&mut b, 88, u32::MAX);
    fs::write(&path, &b).unwrap();
    assert!(SpriteFile::open(&path).is_err());
}

#[test]
fn index_cache_shares_metadata_and_invalidates_changed_archive() {
    use custom_engine::sprite_file::ArchiveCache;
    use std::sync::{Arc, Barrier};
    let fixture = Fixture::new();
    let path = fixture.0.join("chars/original/hero.sff");
    fs::write(&path, original_v1()).unwrap();
    let cache = Arc::new(ArchiveCache::default());
    let barrier = Arc::new(Barrier::new(4));
    let threads: Vec<_> = (0..4)
        .map(|_| {
            let (cache, barrier, path) = (Arc::clone(&cache), Arc::clone(&barrier), path.clone());
            std::thread::spawn(move || {
                barrier.wait();
                let (mut file, hit) = cache.open(&path).unwrap();
                let id = file.find(Id(9000, 1)).unwrap();
                assert_eq!(file.decode(id).unwrap().width, 2);
                hit
            })
        })
        .collect();
    let hits: usize = threads
        .into_iter()
        .map(|t| usize::from(t.join().unwrap()))
        .sum();
    assert_eq!(hits, 3);
    assert!(cache.estimated_bytes() > 0);
    fs::write(&path, original_v2()).unwrap();
    let (mut file, hit) = cache.open(&path).unwrap();
    assert!(!hit);
    assert_eq!(
        file.decode(file.find(Id(9000, 1)).unwrap()).unwrap().width,
        5
    );
}

#[test]
fn preview_key_tracks_kind_and_manifest_archive_air_changes() {
    let fixture = Fixture::new();
    let hero = fixture.0.join("chars/original/hero.def");
    fs::write(
        &hero,
        "[Info]\nname=Original\n[Files]\nsprite=hero.sff\nanim=hero.air",
    )
    .unwrap();
    let archive = hero.with_extension("sff");
    let air = hero.with_extension("air");
    fs::write(&archive, original_v1()).unwrap();
    let key = |kind| {
        preview_data::prepare(&fixture.0, &hero, kind)
            .1
            .unwrap()
            .cache_key()
            .unwrap()
    };
    let first = key(Kind::Small);
    assert_eq!(first, key(Kind::Small));
    assert_ne!(first, key(Kind::Large));
    fs::write(&air, "[Begin Action 0]\n9000,1, 0,0,-1\n").unwrap();
    let second = key(Kind::Small);
    assert_ne!(first, second);
    fs::write(&archive, original_v2()).unwrap();
    let third = key(Kind::Small);
    assert_ne!(second, third);
    fs::write(
        &hero,
        "[Info]\nname=Updated name\n[Files]\nsprite=hero.sff\nanim=hero.air",
    )
    .unwrap();
    assert_ne!(third, key(Kind::Small));
}

#[test]
fn linked_sff1_axes_and_fixed_subheaders() {
    let fixture = Fixture::new();
    let path = fixture.0.join("stages/scene.sff");
    let mut b = original_v1();
    // Older writers sometimes leave the advisory subheader-size field at zero.
    put32(&mut b, 28, 0);
    put16(&mut b, 520, (-7i16) as u16);
    put16(&mut b, 522, 5);
    let linked = u32::from_le_bytes(b[512..516].try_into().unwrap()) as usize;
    put16(&mut b, linked + 8, 17);
    put16(&mut b, linked + 10, (-9i16) as u16);
    fs::write(&path, b).unwrap();
    let mut file = SpriteFile::open(&path).unwrap();
    assert_eq!(file.axis(file.find(Id(9000, 0)).unwrap()), Some((-7, 5)));
    let i = file.find(Id(9000, 1)).unwrap();
    assert_eq!(file.axis(i), Some((17, -9)));
    assert_eq!(file.decode(i).unwrap().width, 2);
}
