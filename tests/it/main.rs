//! Behaviour tests for the loader, decompressor, decoder and analysis. They use small
//! hand-built inputs, so no game data is needed.

mod cpu;

use nds_recomp::analyse::{Origin, SegKind, Segment, analyse_segments};
use nds_recomp::blz;
use nds_recomp::decode::{Flow, Mode, decode_arm, decode_thumb};
use nds_recomp::rom::Rom;

/// "PRE" stored as is, then a compressed block of three literals and nine back-references
/// that expands to "XYZ" repeated.
fn blz_sample() -> Vec<u8> {
    // Tokens in the order the decompressor reads them (from the end backwards).
    let mut stream = vec![0x1F, b'Z', b'Y', b'X'];
    for _ in 0..5 {
        stream.extend([0xF0, 0x00]); // length 18, distance 3
    }
    stream.push(0xC0);
    for _ in 0..2 {
        stream.extend([0xF0, 0x00]);
    }
    stream.reverse();
    let mut data = b"PRE".to_vec();
    data.extend(&stream);
    let enc_len = stream.len() as u32 + 8;
    data.extend(((8u32 << 24) | enc_len).to_le_bytes());
    let total = 3 + 3 + 7 * 18;
    data.extend((total as u32 - data.len() as u32 - 4).to_le_bytes());
    data
}

#[test]
fn blz_expands_back_references_and_keeps_the_raw_prefix() {
    let out = blz::decompress(&blz_sample()).expect("valid sample");
    assert!(out.starts_with(b"PRE"));
    assert!(out[3..].chunks(3).all(|c| c == b"XYZ"));
    assert!(out.len() > blz_sample().len());
}

#[test]
fn blz_rejects_inconsistent_input_without_panicking() {
    let good = blz_sample();
    // Every truncation and every single-byte change must give a result or an error, never a
    // panic; a changed footer must not be accepted silently with the wrong size.
    for cut in 0..good.len() {
        let _ = blz::decompress(&good[..cut]);
    }
    for i in 0..good.len() {
        for v in [0x00, 0x7F, 0xFF] {
            let mut bad = good.clone();
            bad[i] = v;
            let _ = blz::decompress(&bad);
        }
    }
    let mut huge = good.clone();
    let n = huge.len();
    huge[n - 4..].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(blz::decompress(&huge).is_err());
}

#[test]
fn rom_parse_refuses_truncated_or_garbage_files() {
    assert!(Rom::parse(&[0u8; 100]).is_err());
    let mut seed = 0x1234_5678u32;
    for len in [0x200, 0x1000, 0x8000] {
        let mut junk = vec![0u8; len];
        for b in &mut junk {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            *b = (seed >> 24) as u8;
        }
        let _ = Rom::parse(&junk); // must not panic
    }
}

#[test]
fn arm_returns_calls_and_register_jumps_are_told_apart() {
    assert!(matches!(decode_arm(0xE12F_FF1E, 0).flow, Flow::Return { cond: false })); // bx lr
    assert!(matches!(decode_arm(0xE8BD_8000, 0).flow, Flow::Return { .. })); // pop {pc}
    assert!(matches!(decode_arm(0xE49D_F004, 0).flow, Flow::Return { .. })); // ldr pc, [sp], #4
    assert!(matches!(decode_arm(0xE12F_FF13, 0).flow, Flow::IndirectJump { reg: Some(3), .. })); // bx r3
    assert!(matches!(decode_arm(0xE12F_FF33, 0).flow, Flow::IndirectCall { reg: Some(3), .. })); // blx r3
    match decode_arm(0xEB00_0003, 0x100).flow {
        Flow::Call { target, mode: Mode::Arm, .. } => assert!(target > 0x100),
        other => panic!("bl decoded as {other:?}"),
    }
    match decode_arm(0xFA00_0000, 0x100).flow {
        Flow::Call { mode: Mode::Thumb, target, .. } => assert!(target > 0x100), // blx imm
        other => panic!("blx decoded as {other:?}"),
    }
    assert!(matches!(decode_arm(0xEE00_0000, 0).flow, Flow::Invalid)); // cp0: not on the ARM9
}

#[test]
fn thumb_bl_pair_reaches_backwards_and_blx_switches_to_arm() {
    // bl to 0x1000 from 0x2000: offset -0x1004 split across the pair.
    let off = 0x1000i32 - (0x2000 + 4);
    let hi = 0xF000 | ((off >> 12) as u16 & 0x7FF);
    let lo = 0xF800 | ((off >> 1) as u16 & 0x7FF);
    let i = decode_thumb(hi, Some(lo), 0x2000);
    assert_eq!(i.len, 4);
    assert!(matches!(i.flow, Flow::Call { target: 0x1000, mode: Mode::Thumb, .. }));
    let blx = decode_thumb(hi, Some(lo & !0x1000), 0x2000);
    assert!(matches!(blx.flow, Flow::Call { mode: Mode::Arm, .. }));
    assert!(matches!(decode_thumb(hi, None, 0x2000).flow, Flow::Invalid));
    assert!(matches!(decode_thumb(0xBD10, None, 0).flow, Flow::Return { .. })); // pop {r4, pc}
}

fn segment(words: &[u32], thumb_tail: &[u16]) -> Segment {
    let mut data: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
    data.extend(thumb_tail.iter().flat_map(|h| h.to_le_bytes()));
    Segment { name: "test".into(), base: 0x0200_0000, data, kind: SegKind::Static }
}

#[test]
fn calls_and_code_pointers_in_literal_pools_are_followed() {
    let seg = segment(
        &[
            0xE92D_4000, // 00 push {lr}
            0xEB00_0003, // 04 bl 0x18
            0xE59F_0004, // 08 ldr r0, =[0x14]
            0xE8BD_8000, // 0c pop {pc}
            0x0000_0000, // 10
            0x0200_0021, // 14 pointer to the Thumb function at 0x20
            0xE12F_FF1E, // 18 bx lr
            0x0000_0000, // 1c
        ],
        &[0xB500, 0xBD00], // 20 push {lr}; pop {pc}
    );
    let a = analyse_segments(&[seg], 0x0200_0000, &[], &[]);
    let find = |addr| a.functions.iter().find(|f| f.addr == addr);
    assert!(find(0x0200_0018).is_some_and(|f| f.origin == Origin::Call));
    assert!(find(0x0200_0020).is_some_and(|f| f.mode == Mode::Thumb && f.origin == Origin::Pointer));
    let last = a.stages.last().expect("stages");
    assert!(last.coverage.data_bytes >= 4, "the literal pool counts as data");
    assert!(a.stages.windows(2).all(|w| w[1].coverage.code_bytes >= w[0].coverage.code_bytes));
}

#[test]
fn bounded_jump_tables_add_their_cases() {
    let seg = segment(
        &[
            0xE350_0002, // 00 cmp r0, #2
            0x908F_F100, // 04 addls pc, pc, r0, lsl #2
            0xEA00_0003, // 08 b 0x1c (default)
            0xEA00_0002, // 0c case 0
            0xEA00_0001, // 10 case 1
            0xEA00_0000, // 14 case 2
            0x0000_0000, // 18
            0xE12F_FF1E, // 1c bx lr
        ],
        &[],
    );
    let a = analyse_segments(&[seg], 0x0200_0000, &[], &[]);
    assert_eq!(a.counts.jump_tables_resolved, 1);
    assert_eq!(a.counts.jump_table_cases, 3);
    assert!(a.unresolved.is_empty());
}

#[test]
fn unbounded_jump_tables_are_reported_not_guessed() {
    let seg = segment(&[0x908F_F100, 0xE12F_FF1E, 0xE12F_FF1E], &[]); // no cmp before it
    let a = analyse_segments(&[seg], 0x0200_0000, &[], &[]);
    assert_eq!(a.counts.jump_tables_resolved, 0);
    assert!(a.unresolved.iter().any(|u| u.kind == "jump table"));
}

#[test]
fn controls_ini_round_trip_and_mapping() {
    use nds_recomp::controls::Bindings;
    use std::collections::HashSet;
    use winit::keyboard::KeyCode;
    let mut b = Bindings::default();
    // Giving A the key B had swaps them.
    b.set_key(0, KeyCode::KeyZ);
    assert_eq!(b.key[0], Some(KeyCode::KeyZ));
    assert_eq!(b.key[1], Some(KeyCode::KeyX));
    b.pad[2] = 0x0100 | (1 << 17);
    let dir = std::env::temp_dir().join(format!("nds-recomp-ctl-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("controls.ini");
    b.save(&path).unwrap();
    assert_eq!(Bindings::load(&path), b);
    std::fs::remove_dir_all(&dir).unwrap();
    // Nothing held: all released. Z held (now A) and controller DPadUp: A and Up pressed.
    assert_eq!(b.ds_keys(&HashSet::new(), 0), 0x0FFF);
    let held: HashSet<KeyCode> = [KeyCode::KeyZ].into_iter().collect();
    let word = b.ds_keys(&held, 0x0001);
    let a = u32::from(nds_recomp::runtime::key_bit("a").unwrap());
    let up = u32::from(nds_recomp::runtime::key_bit("up").unwrap());
    assert_eq!(word, 0x0FFF & !a & !up);
    // A missing file gives the defaults.
    assert_eq!(Bindings::load(&dir.join("missing.ini")), Bindings::default());
}

#[test]
fn settings_ini_round_trip() {
    use nds_recomp::settings::{BUFFER_SAFE, Layout, Settings};
    let s = Settings {
        window_scale: 3,
        layout: Layout::SideBySide,
        buffer: BUFFER_SAFE,
        volume: 50,
        mute: true,
        game_priority: false,
        history: 16_384,
        ..Default::default()
    };
    let dir = std::env::temp_dir().join(format!("nds-recomp-set-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("settings.ini");
    s.save(&path).unwrap();
    assert_eq!(Settings::load(&path), s);
    assert_eq!(Settings::load(&dir.join("missing.ini")), Settings::default());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn touch_points_round_trip_and_press() {
    use nds_recomp::controls::{Bindings, TouchPoint};
    use std::collections::HashSet;
    use winit::keyboard::KeyCode;
    let mut b = Bindings::default();
    b.touch.push(TouchPoint { x: 200, y: 150, key: Some(KeyCode::KeyT), pad: 0 });
    b.touch.push(TouchPoint { x: 10, y: 20, key: None, pad: 0x0040 | 0x0080 });
    b.stylus = false;
    b.stylus_tap = 1 << 17;
    let dir = std::env::temp_dir().join(format!("nds-recomp-touch-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("controls.ini");
    b.save(&path).unwrap();
    assert_eq!(Bindings::load(&path), b);
    // A bad line is ignored, not fatal.
    std::fs::write(&path, "[touch]\npoint = 999, -4, ???\npoint = 5, 6, KeyQ, A\nstylus = maybe\n").unwrap();
    let l = Bindings::load(&path);
    assert_eq!(l.touch, vec![TouchPoint { x: 5, y: 6, key: Some(KeyCode::KeyQ), pad: 0x1000 }]);
    std::fs::remove_dir_all(&dir).unwrap();
    let held: HashSet<KeyCode> = [KeyCode::KeyT].into_iter().collect();
    assert_eq!(b.touch_from(&held, 0), Some((200, 150)));
    assert_eq!(b.touch_from(&HashSet::new(), 0x0080), Some((10, 20)));
    assert_eq!(b.touch_from(&HashSet::new(), 0), None);
}

#[test]
fn numpad_grid_preset_matches_the_pad() {
    use winit::keyboard::KeyCode;
    let g = nds_recomp::controls::numpad_grid();
    assert_eq!(g.len(), 9);
    let at = |k| g.iter().find(|t| t.key == Some(k)).map(|t| (t.x, t.y));
    assert_eq!(at(KeyCode::Numpad7), Some((32, 24)));
    assert_eq!(at(KeyCode::Numpad5), Some((128, 96)));
    assert_eq!(at(KeyCode::Numpad3), Some((224, 168)));
}
