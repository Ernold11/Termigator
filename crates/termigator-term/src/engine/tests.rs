use super::*;

fn engine() -> Engine {
    Engine::new(20, 5, None, (8, 16)).expect("engine")
}

const CELL: (u16, u16) = (8, 16);

fn text_at(snapshot: &Snapshot, row: usize) -> String {
    snapshot.row_data[row]
        .cells
        .iter()
        .map(|cell| cell.text.as_str())
        .collect()
}

#[test]
fn wide_lines_keep_the_configured_scrollback() {
    // 300 columns of text per line: the old 512-byte budget per line kept far fewer.
    let mut engine = Engine::new(300, 5, Some(2000), (8, 16)).expect("engine");
    let line = "x".repeat(290); // 295 characters: one physical row each
    for i in 0..3000 {
        engine.feed(format!("{i:05}{line}\r\n").as_bytes());
    }
    let text = engine.history_text(false).expect("history");
    let first = text.lines().next().unwrap_or_default();
    let oldest: usize = first[..5].parse().expect("line number");
    // The emulator trims whole pages, so a little less than the limit may stay.
    let kept = 3000 - oldest;
    assert!(
        (1800..=2010).contains(&kept),
        "{kept} lines kept, want about 2000"
    );
}

#[test]
fn plain_text_and_cursor() {
    let mut engine = engine();
    engine.feed(b"hello\r\nworld");
    let snapshot = engine.snapshot().expect("snapshot");
    assert_eq!(text_at(&snapshot, 0), "hello");
    assert_eq!(text_at(&snapshot, 1), "world");
    assert_eq!((snapshot.cursor.x, snapshot.cursor.y), (5, 1));
}

#[test]
fn wide_characters_take_two_columns() {
    let mut engine = engine();
    engine.feed("aąb漢c".as_bytes());
    let snapshot = engine.snapshot().expect("snapshot");
    let cells = &snapshot.row_data[0].cells;
    let widths: Vec<u8> = cells.iter().take(5).map(|cell| cell.width).collect();
    assert_eq!(widths, vec![1, 1, 1, 2, 1]);
    assert_eq!(text_at(&snapshot, 0), "aąb漢c");
}

#[test]
fn reflow_rewraps_wrapped_lines() {
    let mut engine = Engine::new(10, 4, None, (8, 16)).expect("engine");
    engine.feed(b"0123456789abc");
    let narrow = engine.snapshot().expect("snapshot");
    assert!(narrow.row_data[0].wrapped);
    assert_eq!(text_at(&narrow, 0), "0123456789");
    assert_eq!(text_at(&narrow, 1), "abc");

    engine.resize(20, 4, (8, 16)).expect("resize");
    let wide = engine.snapshot().expect("snapshot");
    assert_eq!(text_at(&wide, 0), "0123456789abc");
    assert!(!wide.row_data[0].wrapped);
}

#[test]
fn bracketed_paste_wraps_and_plain_paste_normalizes_newlines() {
    let mut engine = engine();
    engine.feed(b"\x1b[?2004h");
    assert!(engine.bracketed_paste());
    let bytes = engine.encode_paste("one\ntwo", engine.bracketed_paste());
    assert!(bytes.starts_with(b"\x1b[200~"));
    assert!(bytes.ends_with(b"\x1b[201~"));
    assert!(bytes.windows(3).any(|w| w == b"one"));
    engine.feed(b"\x1b[?2004l");
    assert!(!engine.bracketed_paste());
    let bytes = engine.encode_paste("one\ntwo", engine.bracketed_paste());
    assert_eq!(bytes, b"one\rtwo");
    // Windows line ends are one Enter each, not two.
    assert_eq!(engine.encode_paste("one\r\ntwo\r\n", false), b"one\rtwo\r");
    let bytes = engine.encode_paste("one\r\ntwo", true);
    assert_eq!(bytes, b"\x1b[200~one\ntwo\x1b[201~");
}

#[test]
fn selection_marks_cells_and_yields_text() {
    let mut engine = engine();
    engine.feed(b"hello world");
    engine.select((0, 0), (4, 0), false).expect("select");
    let snapshot = engine.snapshot().expect("snapshot");
    assert!(snapshot.row_data[0].cells[0].selected);
    assert!(!snapshot.row_data[0].cells[6].selected);
    let text = engine.selected_text().expect("text");
    assert_eq!(text.trim_end(), "hello");
    engine.clear_selection().expect("clear");
    let snapshot = engine.snapshot().expect("snapshot");
    assert!(!snapshot.row_data[0].cells[0].selected);
}

#[test]
fn osc_events_are_reported() {
    let mut engine = engine();
    engine.feed(b"\x1b]2;title\x1b\\\x1b]7;file:///tmp\x1b\\\x07");
    let events = engine.events();
    assert!(events.contains(&EngineEvent::TitleChanged("title".into())));
    assert!(events.contains(&EngineEvent::PwdChanged("file:///tmp".into())));
    assert!(events.contains(&EngineEvent::Bell));
}

#[test]
fn dsr_answer_is_a_pty_write() {
    let mut engine = engine();
    engine.feed(b"\x1b[5n");
    let events = engine.events();
    assert!(matches!(events.as_slice(), [EngineEvent::PtyWrite(_)]));
}

#[test]
fn key_encoder_follows_application_cursor_mode() {
    let mut engine = engine();
    let up = KeyInput {
        key: Key::ArrowUp,
        ..KeyInput::default()
    };
    assert_eq!(engine.encode_key(&up).expect("encode"), b"\x1b[A");
    engine.feed(b"\x1b[?1h");
    assert_eq!(engine.encode_key(&up).expect("encode"), b"\x1bOA");
}

#[test]
fn ctrl_letter_is_a_control_byte() {
    let mut engine = engine();
    let ctrl_c = KeyInput {
        key: Key::C,
        mods: Mods {
            ctrl: true,
            ..Mods::default()
        },
        text: Some("c".into()),
        ..KeyInput::default()
    };
    assert_eq!(engine.encode_key(&ctrl_c).expect("encode"), b"\x03");
}

#[test]
fn scrollback_and_history_text() {
    let mut engine = Engine::new(10, 2, Some(100), (8, 16)).expect("engine");
    for i in 0..10 {
        engine.feed(format!("line{i}\r\n").as_bytes());
    }
    let bar = engine.scrollbar().expect("scrollbar");
    assert!(bar.total > bar.len);
    let text = engine.history_text(false).expect("history");
    assert!(text.contains("line0"));
    assert!(text.contains("line9"));
    engine.scroll_to_top();
    assert_eq!(engine.scrollbar().expect("scrollbar").offset, 0);
}

#[test]
fn input_does_not_grow_scrollback_without_output() {
    let mut engine = engine();
    engine.feed(b"\x1b[999;999H");
    let bar = engine.scrollbar().expect("scrollbar");
    assert_eq!(bar.total, usize::from(engine.size().1));
}

#[test]
fn wheel_scrolls_the_scrollback_on_the_primary_screen() {
    let mut engine = engine();
    assert_eq!(engine.wheel_target(false), WheelTarget::Scrollback);
    assert!(
        engine
            .encode_wheel(5, 2, -3, Mods::default(), CELL)
            .is_empty()
    );
    // Mouse tracking on the primary screen (a shell with mouse support) still gets the wheel.
    engine.feed(b"\x1b[?1000h");
    assert_eq!(engine.wheel_target(false), WheelTarget::Report);
}

#[test]
fn wheel_on_the_alternate_screen_without_tracking_sends_cursor_keys() {
    // less, man, vim without 'mouse', k9s with the mouse off: the alternate screen has no
    // scrollback, so the wheel becomes Up/Down keys (xterm's alternateScroll, DECSET 1007).
    for enter in [&b"\x1b[?1049h"[..], b"\x1b[?1047h", b"\x1b[?47h"] {
        let mut engine = engine();
        engine.feed(enter);
        assert_eq!(engine.wheel_target(false), WheelTarget::Arrows, "{enter:?}");
        assert_eq!(
            engine.encode_wheel(0, 0, -2, Mods::default(), CELL),
            b"\x1b[A\x1b[A"
        );
        assert_eq!(
            engine.encode_wheel(0, 0, 3, Mods::default(), CELL),
            b"\x1b[B\x1b[B\x1b[B"
        );
        // Application cursor keys (DECCKM), as vim and less set them.
        engine.feed(b"\x1b[?1h");
        assert_eq!(
            engine.encode_wheel(0, 0, -1, Mods::default(), CELL),
            b"\x1bOA"
        );
    }
}

#[test]
fn alternate_scroll_off_keeps_the_wheel_local() {
    let mut engine = engine();
    engine.feed(b"\x1b[?1049h\x1b[?1007l");
    assert_eq!(engine.wheel_target(false), WheelTarget::Scrollback);
    assert!(
        engine
            .encode_wheel(0, 0, -1, Mods::default(), CELL)
            .is_empty()
    );
}

#[test]
fn wheel_is_reported_in_the_format_the_program_chose() {
    let mut engine = engine();
    // k9s (tcell) and neovim with 'mouse=a': tracking plus SGR coordinates.
    for tracking in [&b"\x1b[?1000h"[..], b"\x1b[?1002h", b"\x1b[?1003h"] {
        engine.feed(b"\x1b[?1049h\x1b[?1006h");
        engine.feed(tracking);
        assert_eq!(
            engine.wheel_target(false),
            WheelTarget::Report,
            "{tracking:?}"
        );
        // One report per notch, a press only (buttons 4 and 5 have no release), 1-based cells.
        assert_eq!(
            engine.encode_wheel(4, 2, -1, Mods::default(), CELL),
            b"\x1b[<64;5;3M"
        );
        assert_eq!(
            engine.encode_wheel(4, 2, 2, Mods::default(), CELL),
            b"\x1b[<65;5;3M\x1b[<65;5;3M"
        );
        engine.feed(b"\x1b[?1000l\x1b[?1002l\x1b[?1003l\x1b[?1006l\x1b[?1049l");
    }
    // The X11 format without 1006: button 64 + 32, column and row + 33.
    engine.feed(b"\x1b[?1000h");
    assert_eq!(
        engine.encode_wheel(4, 2, -1, Mods::default(), CELL),
        b"\x1b[M`%#"
    );
    // Ctrl is part of the button code (16).
    engine.feed(b"\x1b[?1006h");
    let ctrl = Mods {
        ctrl: true,
        ..Mods::default()
    };
    assert_eq!(engine.encode_wheel(0, 0, 1, ctrl, CELL), b"\x1b[<81;1;1M");
}

fn motion(engine: &mut Engine, x: u16, y: u16, button: Option<MouseButton>) -> Vec<u8> {
    engine
        .encode_mouse(
            MouseInput {
                action: MouseAction::Motion,
                button,
                x,
                y,
                mods: Mods::default(),
            },
            CELL,
        )
        .expect("encode")
}

#[test]
fn a_motion_is_reported_once_per_cell() {
    // Qt sends a move per pixel; a program tracking every motion (DECSET 1003) is told only when
    // the pointer reaches another cell, as xterm and Ghostty do.
    let mut engine = engine();
    engine.feed(b"\x1b[?1003h\x1b[?1006h");
    assert_eq!(motion(&mut engine, 3, 1, None), b"\x1b[<35;4;2M");
    assert!(motion(&mut engine, 3, 1, None).is_empty());
    assert_eq!(motion(&mut engine, 4, 1, None), b"\x1b[<35;5;2M");
    // A drag (DECSET 1002) right after the press, still in the pressed cell, is no news either.
    engine.feed(b"\x1b[?1003l\x1b[?1002h");
    let press = MouseInput {
        action: MouseAction::Press,
        button: Some(MouseButton::Left),
        x: 6,
        y: 2,
        mods: Mods::default(),
    };
    assert_eq!(
        engine.encode_mouse(press, CELL).expect("press"),
        b"\x1b[<0;7;3M"
    );
    let left = Some(MouseButton::Left);
    assert!(motion(&mut engine, 6, 2, left).is_empty());
    assert_eq!(motion(&mut engine, 7, 2, left), b"\x1b[<32;8;3M");
    // Tracking switched off and on again: the first motion counts, wherever it is.
    engine.feed(b"\x1b[?1002l");
    assert!(motion(&mut engine, 7, 2, left).is_empty());
    engine.feed(b"\x1b[?1002h");
    assert_eq!(motion(&mut engine, 7, 2, left), b"\x1b[<32;8;3M");
}

#[test]
fn pixel_reports_keep_every_motion() {
    // SGR-Pixels (DECSET 1016) reports positions inside a cell, so no motion is dropped.
    let mut engine = engine();
    engine.feed(b"\x1b[?1003h\x1b[?1016h");
    assert!(!motion(&mut engine, 3, 1, None).is_empty());
    assert!(!motion(&mut engine, 3, 1, None).is_empty());
}

#[test]
fn shift_wheel_bypasses_the_program() {
    let mut engine = engine();
    engine.feed(b"\x1b[?1049h\x1b[?1000h\x1b[?1006h");
    assert_eq!(engine.wheel_target(true), WheelTarget::Scrollback);
    let shift = Mods {
        shift: true,
        ..Mods::default()
    };
    assert!(engine.encode_wheel(0, 0, -1, shift, CELL).is_empty());
}

#[test]
fn bold_ansi_colours_are_drawn_bright() {
    let mut engine = engine();
    engine.feed(
        b"\x1b[1;30mA\x1b[0m\x1b[30mB\x1b[0m\x1b[1;37mC\x1b[0m\x1b[1;91mD\x1b[1;38;2;1;2;3mE",
    );
    let snapshot = engine.snapshot().expect("snapshot");
    let palette = snapshot.colors.palette;
    let fg = |x: usize| snapshot.row_data[0].cells[x].style.fg;
    assert_eq!(fg(0), Some(palette[8]), "bold black is bright black");
    assert_eq!(fg(1), Some(palette[0]), "plain black stays");
    assert_eq!(fg(2), Some(palette[15]), "bold white is bright white");
    assert_eq!(fg(3), Some(palette[9]), "bright red stays bright red");
    assert_eq!(
        fg(4),
        Some(Rgb { r: 1, g: 2, b: 3 }),
        "truecolor is left alone"
    );
}

#[test]
fn the_cursor_is_hidden_while_the_view_shows_the_history() {
    let mut engine = engine();
    for i in 0..20 {
        engine.feed(format!("line{i}\r\n").as_bytes());
    }
    assert!(engine.snapshot().expect("snapshot").cursor.visible);
    engine.scroll(-5);
    assert!(
        !engine.snapshot().expect("snapshot").cursor.visible,
        "drawn at (0, 0)"
    );
    engine.scroll_to_bottom();
    assert!(engine.snapshot().expect("snapshot").cursor.visible);
}

#[test]
fn copying_a_soft_wrapped_line_gives_one_line() {
    let mut engine = Engine::new(10, 5, None, CELL).expect("engine");
    engine.feed("zażółć gęślą jaźń\r\n".as_bytes());
    assert!(engine.snapshot().expect("snapshot").row_data[0].wrapped);
    engine.select((0, 0), (6, 1), false).expect("select");
    assert_eq!(engine.selected_text().expect("text"), "zażółć gęślą jaźń");
}

#[test]
fn copying_keeps_hard_line_ends_and_joins_soft_wraps() {
    let mut engine = Engine::new(10, 6, None, CELL).expect("engine");
    // Row 0-1: one logical line; row 2: its own line; row 3-4: another wrapped line.
    engine.feed(b"0123456789abc\r\nshort\r\nABCDEFGHIJxyz");
    engine.select((0, 0), (2, 4), false).expect("select");
    assert_eq!(
        engine.selected_text().expect("text"),
        "0123456789abc\nshort\nABCDEFGHIJxyz"
    );
}

#[test]
fn copying_a_fragment_across_a_soft_wrap() {
    let mut engine = Engine::new(10, 5, None, CELL).expect("engine");
    engine.feed(b"one two three four");
    // "two three" starts at column 4 of row 0 and ends at column 2 of row 1.
    engine.select((4, 0), (2, 1), false).expect("select");
    assert_eq!(engine.selected_text().expect("text"), "two three");
}

#[test]
fn copying_keeps_inner_spaces_of_a_wrapped_line() {
    let mut engine = Engine::new(10, 5, None, CELL).expect("engine");
    // A space falls exactly on the wrap boundary (column 9) and there are runs of spaces.
    engine.feed(b"a  b     c   d  e");
    engine.select((0, 0), (6, 1), false).expect("select");
    assert_eq!(engine.selected_text().expect("text"), "a  b     c   d  e");
}

#[test]
fn copying_after_a_resize_follows_the_new_wrapping() {
    let mut engine = Engine::new(20, 5, None, CELL).expect("engine");
    engine.feed(b"0123456789abcdefghij-tail\r\nnext");
    engine.resize(8, 8, CELL).expect("narrow");
    engine.select((0, 0), (3, 4), false).expect("select");
    assert_eq!(
        engine.selected_text().expect("text"),
        "0123456789abcdefghij-tail\nnext"
    );
    engine.resize(40, 5, CELL).expect("wide");
    engine.select((0, 0), (3, 1), false).expect("select");
    assert_eq!(
        engine.selected_text().expect("text"),
        "0123456789abcdefghij-tail\nnext"
    );
}

#[test]
fn url_at_finds_the_link_on_its_own_columns() {
    // 漢字 takes columns 0-3, the URL 5-25.
    let mut engine = Engine::new(60, 4, Some(100), CELL).expect("engine");
    engine.feed("漢字 https://example.com/x end".as_bytes());
    assert_eq!(engine.url_at(4, 0), None);
    assert_eq!(
        engine.url_at(5, 0),
        Some("https://example.com/x".to_owned())
    );
    assert_eq!(
        engine.url_at(25, 0),
        Some("https://example.com/x".to_owned())
    );
    assert_eq!(engine.url_at(26, 0), None);
    // A gap of empty cells before the URL (columns 2-6), the URL at 7-25.
    let mut engine = Engine::new(60, 4, Some(100), CELL).expect("engine");
    engine.feed(b"ab\x1b[5Chttps://example.org");
    assert_eq!(engine.url_at(3, 0), None);
    assert_eq!(engine.url_at(7, 0), Some("https://example.org".to_owned()));
    assert_eq!(engine.url_at(25, 0), Some("https://example.org".to_owned()));
}

#[test]
fn block_selection_keeps_one_line_per_row() {
    let mut engine = Engine::new(10, 5, None, CELL).expect("engine");
    engine.feed(b"0123456789abcdefghij");
    engine.select((2, 0), (4, 1), true).expect("select");
    assert_eq!(engine.selected_text().expect("text"), "234\ncde");
}

#[test]
fn function_and_navigation_keys_send_xterm_sequences() {
    let mut engine = engine();
    let mut send = |key| {
        let bytes = engine
            .encode_key(&KeyInput {
                key,
                ..KeyInput::default()
            })
            .expect("encode");
        String::from_utf8(bytes).expect("ascii")
    };
    for (key, want) in [
        (Key::F1, "\x1bOP"),
        (Key::F2, "\x1bOQ"),
        (Key::F3, "\x1bOR"),
        (Key::F4, "\x1bOS"),
        (Key::F5, "\x1b[15~"),
        (Key::F6, "\x1b[17~"),
        (Key::F7, "\x1b[18~"),
        (Key::F8, "\x1b[19~"),
        (Key::F9, "\x1b[20~"),
        (Key::F10, "\x1b[21~"),
        (Key::F11, "\x1b[23~"),
        (Key::F12, "\x1b[24~"),
        (Key::ArrowUp, "\x1b[A"),
        (Key::ArrowDown, "\x1b[B"),
        (Key::ArrowRight, "\x1b[C"),
        (Key::ArrowLeft, "\x1b[D"),
        (Key::Home, "\x1b[H"),
        (Key::End, "\x1b[F"),
        (Key::Insert, "\x1b[2~"),
        (Key::Delete, "\x1b[3~"),
        (Key::PageUp, "\x1b[5~"),
        (Key::PageDown, "\x1b[6~"),
        (Key::Enter, "\r"),
        (Key::Tab, "\t"),
        (Key::Backspace, "\x7f"),
        (Key::Escape, "\x1b"),
    ] {
        assert_eq!(send(key), want, "{key:?}");
    }
}

#[test]
fn middle_right_and_release_are_reported_in_sgr() {
    let mut engine = engine();
    engine.feed(b"\x1b[?1000h\x1b[?1006h");
    let mut report = |action, button| {
        let bytes = engine
            .encode_mouse(
                MouseInput {
                    action,
                    button,
                    x: 2,
                    y: 1,
                    mods: Mods::default(),
                },
                CELL,
            )
            .expect("mouse");
        String::from_utf8(bytes).expect("ascii")
    };
    let press = MouseAction::Press;
    assert_eq!(report(press, Some(MouseButton::Middle)), "\x1b[<1;3;2M");
    assert_eq!(report(press, Some(MouseButton::Right)), "\x1b[<2;3;2M");
    assert_eq!(
        report(MouseAction::Release, Some(MouseButton::Left)),
        "\x1b[<0;3;2m"
    );
}

#[test]
fn clipboard_writes_and_notifications_reach_the_host() {
    let mut engine = engine();
    engine.feed(b"\x1b]52;c;aGVsbG8=\x07\x1b]777;notify;Build;done\x07");
    let events = engine.events();
    assert!(
        events.iter().any(|e| matches!(
            e,
            EngineEvent::ClipboardWrite { selection: false, contents }
                if contents.iter().any(|(_, data)| data == b"hello")
        )),
        "{events:?}"
    );
    assert!(
        events.contains(&EngineEvent::Notification {
            title: "Build".into(),
            body: "done".into()
        }),
        "{events:?}"
    );
}

#[test]
fn underline_styles_and_cursor_shapes_come_through() {
    let mut engine = engine();
    engine.feed(b"\x1b[4:1ma\x1b[4:2mb\x1b[4:3mc\x1b[4:4md\x1b[4:5me\x1b[24mf");
    let snapshot = engine.snapshot().expect("snapshot");
    let got: Vec<Underline> = snapshot.row_data[0]
        .cells
        .iter()
        .take(6)
        .map(|cell| cell.style.underline)
        .collect();
    use Underline as U;
    assert_eq!(
        got,
        [
            U::Single,
            U::Double,
            U::Curly,
            U::Dotted,
            U::Dashed,
            U::None
        ]
    );
    for (decscusr, want) in [
        (b"\x1b[2 q", CursorShape::Block),
        (b"\x1b[4 q", CursorShape::Underline),
        (b"\x1b[6 q", CursorShape::Bar),
    ] {
        engine.feed(decscusr);
        assert_eq!(engine.snapshot().expect("snapshot").cursor.shape, want);
    }
}

#[test]
fn vt_dump_keeps_links_and_url_at_reads_them() {
    let mut engine = engine();
    engine.feed(b"\x1b]8;;https://example.com/x\x07here\x1b]8;;\x07 \x1b[31mred\x1b[0m");
    assert_eq!(
        engine.url_at(1, 0).as_deref(),
        Some("https://example.com/x")
    );
    assert_eq!(engine.url_at(6, 0), None);
    assert_eq!(engine.url_at(1, 99), None);
    let vt = engine.text(TextFormat::Vt, false).expect("vt");
    assert!(vt.contains("\x1b["), "{vt:?}");
    assert!(!engine.history_text(false).expect("plain").contains('\x1b'));
}

#[test]
fn words_lines_and_screen_ranges_select_and_clear() {
    let mut engine = engine();
    engine.feed(b"alpha beta");
    engine.select_word((7, 0)).expect("word");
    assert_eq!(engine.selected_text().expect("text"), "beta");
    engine.select_line((1, 0)).expect("line");
    assert_eq!(engine.selected_text().expect("text"), "alpha beta");
    engine.select_screen((0, 0), (4, 0), false).expect("screen");
    assert_eq!(engine.selected_text().expect("text"), "alpha");
    engine.clear_selection().expect("clear");
    assert_eq!(engine.selected_text().expect("text"), "");
    // A cell outside the grid is an error the caller can show, not a panic.
    let error = engine
        .select((0, 0), (500, 500), false)
        .expect_err("outside");
    assert!(
        error.to_string().starts_with("terminal engine: "),
        "{error}"
    );
}

#[test]
fn history_limit_scrolling_and_clear() {
    let mut engine = engine();
    for i in 0..50 {
        engine.feed(format!("line{i}\r\n").as_bytes());
    }
    let bar = engine.scrollbar().expect("bar");
    engine.scroll_to_top();
    assert_eq!(engine.scrollbar().expect("bar").offset, 0);
    engine.scroll_to_row(3);
    assert_eq!(engine.scrollbar().expect("bar").offset, 3);
    engine.scroll(-2);
    assert_eq!(engine.scrollbar().expect("bar").offset, 1);
    engine.scroll_to_bottom();
    assert_eq!(engine.scrollbar().expect("bar").offset, bar.offset);
    engine.clear();
    assert!(
        engine
            .history_text(false)
            .expect("history")
            .trim()
            .is_empty()
    );
    assert_eq!(engine.size(), (20, 5));
    assert!(format!("{engine:?}").contains("cols: 20"));
}
