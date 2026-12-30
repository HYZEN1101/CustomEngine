mod support;
use custom_engine::{
    preview_data::{self, Kind},
    sprite_file::{Id, ImageData, SpriteFile},
};
use std::{fs, path::PathBuf};

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let path = support::reserve_temp("custom-engine-sprites");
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

#[test]
fn act_remaps_shared_v1_colors_without_affecting_independent_sprite_or_other_reader() {
    use custom_engine::{catalog::Def, palette, sprite_file::ArchiveCache};
    let fixture = Fixture::new();
    let path = fixture.0.join("chars/original/hero.sff");
    let manifest = path.with_extension("def");
    // Add a third, independent PCX palette after the linked sprite.
    let mut bytes = original_v1();
    let link_at = u32::from_le_bytes(bytes[512..516].try_into().unwrap()) as usize;
    let mut data = bytes[544..link_at].to_vec();
    let len = data.len();
    data[len - 765..len - 762].copy_from_slice(&[200, 90, 10]); // index 1
    let third = bytes.len();
    put32(&mut bytes, 20, 3);
    put32(&mut bytes, link_at, third as u32);
    bytes.resize(third + 32, 0);
    put32(&mut bytes, third + 4, data.len() as u32);
    put16(&mut bytes, third + 12, 12);
    bytes.extend(data);
    fs::write(&path, bytes).unwrap();
    let mut act = vec![0; 768];
    act[762..765].copy_from_slice(&[10, 20, 30]);
    fs::write(path.with_file_name("alt.ACT"), act).unwrap();
    let def = Def::parse("[Info]\npal.defaults=3,2\n[Files]\npal2=alt.act\npal3=missing.act");
    let cache = ArchiveCache::default();
    let (mut remapped, _) = cache.open(&path).unwrap();
    assert!(remapped.uses_character_palette(remapped.find(Id(9000, 0)).unwrap()));
    assert!(remapped.uses_character_palette(remapped.find(Id(9000, 1)).unwrap()));
    assert!(!remapped.uses_character_palette(remapped.find(Id(12, 0)).unwrap()));
    let info =
        palette::configure(&fixture.0, &manifest, &def, &mut remapped, None, || false).unwrap();
    assert_eq!(info.slots, vec![2]);
    assert_eq!(info.chosen, Some(2));
    let colors = |f: &mut SpriteFile, id: Id| {
        let ImageData::Indexed(_, pal) = f.decode(f.find(id).unwrap()).unwrap().data else {
            panic!("expected indexed");
        };
        assert_eq!(pal[0][3], 0);
        pal[1]
    };
    assert_eq!(colors(&mut remapped, Id(9000, 0)), [10, 20, 30, 255]);
    assert_eq!(colors(&mut remapped, Id(9000, 1)), [10, 20, 30, 255]);
    assert_eq!(colors(&mut remapped, Id(12, 0)), [200, 90, 10, 255]);
    let (mut normal, hit) = cache.open(&path).unwrap();
    assert!(hit);
    assert_eq!(colors(&mut normal, Id(9000, 1)), [75, 210, 190, 255]);
}

#[test]
fn v1_portrait_first_archives_remap_idle_palette_not_portrait_owner() {
    use custom_engine::{catalog::Def, palette};
    let fixture = Fixture::new();
    let path = fixture.0.join("chars/original/hero.sff");
    // 9000,0 first, 9000,1 links it; then an independent 0,0
    // shared with 0,1, as observed in legacy roster archives.
    let mut bytes = original_v1();
    let first_link = u32::from_le_bytes(bytes[512..516].try_into().unwrap()) as usize;
    let mut stand = bytes[544..first_link].to_vec();
    let len = stand.len();
    stand[len - 765..len - 762].copy_from_slice(&[200, 90, 10]);
    let idle_at = bytes.len();
    let idle_link = idle_at + 32 + stand.len();
    let effect_at = idle_link + 32;
    let mut effect = stand.clone();
    effect[len - 765..len - 762].copy_from_slice(&[30, 40, 50]);
    put32(&mut bytes, 20, 5);
    put32(&mut bytes, first_link, idle_at as u32);
    bytes.resize(effect_at + 32, 0);
    put32(&mut bytes, idle_at, idle_link as u32);
    put32(&mut bytes, idle_at + 4, stand.len() as u32);
    bytes[idle_at + 32..idle_link].copy_from_slice(&stand);
    put32(&mut bytes, idle_link, effect_at as u32);
    put16(&mut bytes, idle_link + 14, 1);
    put16(&mut bytes, idle_link + 16, 2);
    bytes[idle_link + 18] = 1;
    put32(&mut bytes, effect_at + 4, effect.len() as u32);
    put16(&mut bytes, effect_at + 12, 1000);
    bytes.extend(effect);
    fs::write(&path, &bytes).unwrap();
    let mut act = vec![0; 768];
    act[762..765].copy_from_slice(&[10, 20, 30]);
    fs::write(path.with_file_name("test.act"), act).unwrap();
    let def = Def::parse("[Files]\npal1=test.act\npal7=test.act");
    let mut file = SpriteFile::open(&path).unwrap();
    assert_eq!(file.character_palette_base(), Some(2));
    for (id, recolor) in [
        (Id(9000, 0), false),
        (Id(9000, 1), false),
        (Id(0, 0), true),
        (Id(0, 1), true),
        (Id(1000, 0), false),
    ] {
        assert_eq!(file.uses_character_palette(file.find(id).unwrap()), recolor);
    }
    let info = palette::configure(
        &fixture.0,
        &path.with_extension("def"),
        &def,
        &mut file,
        Some(7),
        || false,
    )
    .unwrap();
    assert_eq!(info.slots, vec![1, 7]); // Keep deliberate slot aliases.
    assert_eq!(info.chosen, Some(7));
    for (id, expected) in [
        (Id(9000, 0), [75, 210, 190, 255]),
        (Id(9000, 1), [75, 210, 190, 255]),
        (Id(0, 0), [10, 20, 30, 255]),
        (Id(0, 1), [10, 20, 30, 255]),
        (Id(1000, 0), [30, 40, 50, 255]),
    ] {
        let ImageData::Indexed(_, pal) = file.decode(file.find(id).unwrap()).unwrap().data else {
            panic!("expected indexed");
        };
        assert_eq!(pal[1], expected, "sprite {id:?}");
    }
    // If 0,0 is absent, another group 0 sprite still selects its owner.
    put16(&mut bytes, idle_at + 14, 2);
    fs::write(&path, &bytes).unwrap();
    assert_eq!(
        SpriteFile::open(&path).unwrap().character_palette_base(),
        Some(2)
    );
}

#[test]
fn embedded_v2_palette_slots_remap_only_main_palette_and_resolve_links() {
    use custom_engine::{catalog::Def, palette};
    let fixture = Fixture::new();
    let path = fixture.0.join("chars/original/hero.sff");
    let manifest = path.with_extension("def");
    // Two 1x1 indexed sprites and four SFF2 palette records:
    // (1,1) base, (1,2) variant, (2,1) independent, (1,3) link to variant.
    let mut b = vec![0u8; 68 + 56 + 64 + 24 + 2];
    let ptable = 124usize;
    let payload = 188usize;
    let total = b.len() as u32;
    b[..12].copy_from_slice(b"ElecbyteSpr\0");
    b[13] = 1;
    b[15] = 2;
    for (i, v) in [
        (36, 68),
        (40, 2),
        (44, ptable as u32),
        (48, 4),
        (52, payload as u32),
        (56, 26),
        (60, total),
    ] {
        put32(&mut b, i, v);
    }
    for (j, p) in [(0, 0), (1, 2)] {
        let off = 68 + j * 28;
        put16(&mut b, off, j as u16);
        put16(&mut b, off + 4, 1);
        put16(&mut b, off + 6, 1);
        b[off + 15] = 8;
        put32(&mut b, off + 16, 24 + j as u32);
        put32(&mut b, off + 20, 1);
        put16(&mut b, off + 24, p);
    }
    for (j, (group, number)) in [(1, 1), (1, 2), (2, 1), (1, 3)].into_iter().enumerate() {
        let off = ptable + j * 16;
        put16(&mut b, off, group);
        put16(&mut b, off + 2, number);
        put16(&mut b, off + 4, 2);
        if j == 3 {
            put16(&mut b, off + 6, 1);
        } else {
            put32(&mut b, off + 8, (j * 8) as u32);
            put32(&mut b, off + 12, 8);
        }
    }
    for (j, color) in [[80, 90, 100, 255], [1, 2, 3, 255], [220, 33, 44, 255]]
        .into_iter()
        .enumerate()
    {
        b[payload + j * 8 + 4..payload + j * 8 + 8].copy_from_slice(&color);
    }
    b[payload + 24..].copy_from_slice(&[1, 1]);
    fs::write(&path, b).unwrap();
    let mut file = SpriteFile::open(&path).unwrap();
    let def = Def::parse("[Info]\npal.defaults=3");
    let info = palette::configure(&fixture.0, &manifest, &def, &mut file, None, || false).unwrap();
    assert_eq!(info.slots, vec![1, 2, 3]);
    assert_eq!(info.chosen, Some(3));
    let mut bank = palette::load_bank(&fixture.0, &manifest, &def, &mut file, || false).unwrap();
    assert!(bank.load_effects(&mut file, || true).is_err());
    bank.load_effects(&mut file, || false).unwrap();
    assert!(bank.effect_colors(Id(9, 9)).is_none());
    let linked = bank.effect_colors(Id(1, 3)).unwrap();
    let independent = bank.effect_colors(Id(2, 1)).unwrap();
    let bitmap =
        custom_engine::stage_scene::Bitmap::indexed(2, 1, (0, 0), vec![0, 1], vec![[255; 4]; 256])
            .unwrap();
    assert_eq!(
        &bitmap.native_rgba(true, Some(linked))[4..],
        &[1, 2, 3, 255]
    );
    assert_eq!(
        &bitmap.native_rgba(true, Some(independent))[4..],
        &[220, 33, 44, 255]
    );
    assert_eq!(bitmap.native_rgba(true, Some(linked))[3], 0);
    assert_eq!(&bitmap.native_rgba(true, None)[4..], &[255; 4]);
    let rgba = custom_engine::stage_scene::Bitmap::rgba(1, 1, (0, 0), vec![9, 8, 7, 255]).unwrap();
    assert_eq!(rgba.native_rgba(true, Some(independent)), [9, 8, 7, 255]);
    let get = |f: &mut SpriteFile, id: Id| {
        let ImageData::Indexed(_, pal) = f.decode(f.find(id).unwrap()).unwrap().data else {
            panic!("expected indexed");
        };
        pal[1]
    };
    assert_eq!(get(&mut file, Id(0, 0)), [1, 2, 3, 255]);
    assert_eq!(get(&mut file, Id(1, 0)), [220, 33, 44, 255]);
}
