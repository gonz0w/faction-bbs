use faction_terminal::{
    Menu, Theme,
    notice::{self, Frame},
};
const N: &str = "0123456789abcdef0123456789abcdef";

#[test]
fn notice_codec_has_exact_version_token_and_canonical_bounded_sequence() {
    for (frame, payload) in [
        (Frame::Capability, "cap".into()),
        (Frame::Bound(N.into()), format!("bound;{N}")),
        (Frame::Slot(N.into(), 1), format!("slot;{N};1")),
        (
            Frame::Slot(N.into(), u32::MAX),
            format!("slot;{N};4294967295"),
        ),
    ] {
        assert_eq!(notice::parse_frame(&payload).unwrap(), frame);
        assert_eq!(
            notice::encode_frame(&frame).unwrap(),
            format!("\x1b]7770;FACTION-NOTICE1;{payload}\x07")
        );
    }
    for payload in [
        "cap;extra".into(),
        "bound;x".into(),
        format!("slot;{N};0"),
        format!("slot;{N};01"),
        format!("slot;{N};+1"),
        format!("slot;{N};4294967296"),
        format!("slot;{N};1;extra"),
        format!("slot;{};1", N.to_uppercase()),
        "x".repeat(81),
    ] {
        assert!(notice::parse_frame(&payload).is_err(), "{payload}");
    }
    assert_eq!(
        notice::encode_back(N).unwrap(),
        format!("@NOTICE1 back {N}")
    );
    assert_eq!(
        notice::parse_back(&format!("@NOTICE1 back {N}\r\n")).unwrap(),
        N
    );
    for line in [
        format!("@NOTICE1  back {N}"),
        format!("@NOTICE1 back {N} extra"),
        format!("@NOTICE2 back {N}"),
        "@NOTICE1 back x".into(),
        " ".repeat(100_000),
    ] {
        assert!(notice::parse_back(&line).is_err());
    }
}

#[test]
fn notice_row_moves_all_content_and_keeps_compact_recovery_inside_eighteen_rows() {
    let theme = Theme::default();
    for columns in [40, 80] {
        let ordinary = Menu::with_columns(&theme, true, columns).render();
        let mut menu = Menu::with_columns(&theme, true, columns).with_notice_row(true);
        let output = menu.render();
        assert!(ordinary.contains("\x1b[1;"));
        assert!(output.contains("\x1b[2;"));
        assert!(!output.contains("\x1b[1;"));
        assert!(output.contains("Ctrl-C exits; Esc: Enter to recover."));
        for control in output.split("\x1b[").skip(1) {
            if let Some((row, tail)) = control.split_once(';')
                && tail.contains('H')
                && row.bytes().all(|b| b.is_ascii_digit())
            {
                assert!(row.parse::<usize>().unwrap() <= 18, "{control}");
            }
        }
        let previous = menu.focus();
        menu.feed(faction_terminal::Key::Down);
        let redraw = menu.redraw(previous);
        assert!(!redraw.contains("\x1b[2J"));
        assert!(!menu.needs_full_redraw(previous));
        assert!(!redraw.contains("\x1b[5;"), "partial rows must shift too");
    }
}

// Cell oracle independent of the menu's coordinate helpers; wrapping fails.
fn paint(frame: &str, cells: &mut [Vec<u8>]) {
    let (mut row, mut col, mut i) = (0, 0, 0);
    let bytes = frame.as_bytes();
    while i < bytes.len() {
        if bytes[i] == 27 {
            assert_eq!(bytes[i + 1], b'[');
            let start = i + 2;
            i = start;
            while bytes[i].is_ascii_digit() || bytes[i] == b';' {
                i += 1;
            }
            let params = &frame[start..i];
            match bytes[i] {
                b'H' => {
                    let pair: Vec<usize> = if params.is_empty() {
                        vec![1, 1]
                    } else {
                        params.split(';').map(|p| p.parse().unwrap()).collect()
                    };
                    (row, col) = (pair[0] - 1, pair[1] - 1);
                    assert!(row < cells.len() && col < cells[0].len());
                }
                b'J' => {
                    assert_eq!(params, "2");
                    for line in cells.iter_mut() {
                        line.fill(b' ');
                    }
                }
                b'm' => (),
                _ => panic!("unexpected menu control"),
            }
        } else {
            assert!(
                row < cells.len() && col < cells[0].len(),
                "wrapped or scrolled"
            );
            assert!(bytes[i].is_ascii_graphic() || bytes[i] == b' ');
            cells[row][col] = bytes[i];
            col += 1;
        }
        i += 1;
    }
}
#[test]
fn notice_grid_list_and_full_window_redraws_preserve_focus_cells_and_reserved_row() {
    let grid =
        Theme::load(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../themes/grid"))
            .unwrap();
    let mut complete_window = false;
    for mut theme in [Theme::default(), grid] {
        theme.set_files_enabled(true).unwrap();
        theme.set_doors_enabled(true);
        for columns in [40, 80, 132] {
            let mut menu = Menu::with_columns(&theme, true, columns).with_notice_row(true);
            let mut actual = vec![vec![b' '; usize::from(columns)]; 18];
            paint(&menu.render(), &mut actual);
            for _ in 0..theme.entries().len() * 2 {
                let before = menu.focus();
                menu.feed(faction_terminal::Key::Next);
                let delta = menu.redraw(before);
                assert_eq!(delta.contains("\x1b[2J"), menu.needs_full_redraw(before));
                complete_window |= menu.needs_full_redraw(before);
                paint(&delta, &mut actual);
                let mut expected = vec![vec![b' '; usize::from(columns)]; 18];
                paint(&menu.render(), &mut expected);
                assert_eq!(actual, expected);
                assert!(actual[0].iter().all(|b| *b == b' '));
                assert_eq!(actual.iter().flatten().filter(|b| **b == b'>').count(), 1);
            }
        }
    }
    assert!(
        complete_window,
        "must exercise a complete list-window redraw"
    );
}
