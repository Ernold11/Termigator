//! VT conformance through the public [`Engine`] facade: a table of byte streams with the screen,
//! cursor or cell attribute each must leave behind.
//!
//! Cases stay inside what the facade exposes (no backend types): the viewport snapshot (text,
//! width, style), the cursor, the mode flags, key encoding and the drained events. Assertions carry
//! the case name, so a failure says which rule broke.

use termigator_term::engine::{
    CursorShape, Damage, Engine, EngineEvent, Key, KeyInput, Rgb, Snapshot, Underline,
};

/// One screen case: feed `input` into a `cols` x `rows` engine, then check every row (the rest must
/// be empty) and the cursor.
struct ScreenCase {
    name: &'static str,
    cols: u16,
    rows: u16,
    input: &'static [u8],
    /// Rows with blank cells as spaces, trailing blanks trimmed.
    screen: &'static [&'static str],
    cursor: (u16, u16),
}

/// A row as the terminal shows it: a cell without text is one space (a gap a program opened with
/// ICH or ECH still takes its column); trailing blanks are trimmed.
fn row_text(snapshot: &Snapshot, row: usize) -> String {
    let text: String = snapshot.row_data[row]
        .cells
        .iter()
        .map(|cell| {
            if cell.text.is_empty() {
                " "
            } else {
                cell.text.as_str()
            }
        })
        .collect();
    text.trim_end().to_owned()
}

fn snapshot_of(cols: u16, rows: u16, input: &[u8]) -> Snapshot {
    let mut engine = Engine::new(cols, rows, Some(1000), (8, 16)).expect("engine");
    engine.feed(input);
    engine.snapshot().expect("snapshot")
}

fn check(snapshot: &Snapshot, name: &str, screen: &[&str], cursor: (u16, u16)) {
    for (row, expected) in screen.iter().enumerate() {
        assert_eq!(
            row_text(snapshot, row),
            *expected,
            "{name}: row {row} after the input"
        );
    }
    for row in screen.len()..snapshot.rows as usize {
        assert_eq!(
            row_text(snapshot, row),
            "",
            "{name}: row {row} should stay empty"
        );
    }
    assert_eq!(
        (snapshot.cursor.x, snapshot.cursor.y),
        cursor,
        "{name}: cursor"
    );
}

/// The screen/cursor table. A `\r` is CR, `\n` is LF, `\x08` is BS, `\t` is TAB; every escape is
/// what a program (a pager, a shell, a full-screen UI) sends.
const SCREEN_CASES: &[ScreenCase] = &[
    // CUP: cursor position, 1-based row and column.
    ScreenCase {
        name: "CUP 3;5",
        cols: 20,
        rows: 5,
        input: b"\x1b[3;5H",
        screen: &[],
        cursor: (4, 2),
    },
    // CUU / CUD: relative vertical moves, clamped to the screen.
    ScreenCase {
        name: "CUU 2 then CUD 1",
        cols: 20,
        rows: 5,
        input: b"\x1b[5;5H\x1b[2A\x1b[1B",
        screen: &[],
        cursor: (4, 3),
    },
    // CUF / CUB: relative horizontal moves.
    ScreenCase {
        name: "CUF 5 then CUB 2",
        cols: 20,
        rows: 5,
        input: b"\x1b[1;1H\x1b[5C\x1b[2D",
        screen: &[],
        cursor: (3, 0),
    },
    // CR returns to column 0, TAB advances to the next 8-column stop, LF goes down, BS goes left.
    ScreenCase {
        name: "CR/TAB/LF/BS",
        cols: 20,
        rows: 5,
        input: b"abc\r\t\n\x08",
        screen: &["abc"],
        cursor: (7, 1),
    },
    // ED 0: erase from the cursor to the end of the screen; the cursor stays.
    ScreenCase {
        name: "ED 0",
        cols: 20,
        rows: 5,
        input: b"abc\r\ndef\x1b[2;2H\x1b[0J",
        screen: &["abc", "d"],
        cursor: (1, 1),
    },
    // ED 1: erase from the start of the screen through the cursor, inclusive.
    ScreenCase {
        name: "ED 1",
        cols: 20,
        rows: 5,
        input: b"abc\r\ndef\x1b[2;2H\x1b[1J",
        screen: &["", "  f"],
        cursor: (1, 1),
    },
    // ED 2: erase the whole screen, leaving the cursor where it was.
    ScreenCase {
        name: "ED 2",
        cols: 20,
        rows: 5,
        input: b"abc\r\ndef\x1b[2;2H\x1b[2J",
        screen: &[],
        cursor: (1, 1),
    },
    // EL 0: erase from the cursor to the end of the line.
    ScreenCase {
        name: "EL 0",
        cols: 20,
        rows: 5,
        input: b"abcdef\x1b[1;4H\x1b[0K",
        screen: &["abc"],
        cursor: (3, 0),
    },
    // EL 1: erase from the start of the line through the cursor, inclusive.
    ScreenCase {
        name: "EL 1",
        cols: 20,
        rows: 5,
        input: b"abcdef\x1b[1;4H\x1b[1K",
        screen: &["    ef"],
        cursor: (3, 0),
    },
    // EL 2: erase the whole line without moving the cursor.
    ScreenCase {
        name: "EL 2",
        cols: 20,
        rows: 5,
        input: b"abcdef\x1b[1;4H\x1b[2K",
        screen: &[],
        cursor: (3, 0),
    },
    // IL: insert a blank line at the cursor, pushing the rest down inside the screen.
    ScreenCase {
        name: "IL 1",
        cols: 20,
        rows: 5,
        input: b"one\r\ntwo\r\nthree\x1b[1;1H\x1b[1L",
        screen: &["", "one", "two", "three"],
        cursor: (0, 0),
    },
    // DL: delete the cursor's line, pulling the rest up.
    ScreenCase {
        name: "DL 1",
        cols: 20,
        rows: 5,
        input: b"one\r\ntwo\r\nthree\x1b[1;1H\x1b[1M",
        screen: &["two", "three"],
        cursor: (0, 0),
    },
    // ICH: insert blank cells at the cursor, shifting the rest right.
    ScreenCase {
        name: "ICH 2",
        cols: 20,
        rows: 5,
        input: b"abcdef\x1b[1;3H\x1b[2@",
        screen: &["ab  cdef"],
        cursor: (2, 0),
    },
    // DCH: delete cells at the cursor, shifting the rest left.
    ScreenCase {
        name: "DCH 2",
        cols: 20,
        rows: 5,
        input: b"abcdef\x1b[1;3H\x1b[2P",
        screen: &["abef"],
        cursor: (2, 0),
    },
    // ECH: erase cells at the cursor without shifting anything.
    ScreenCase {
        name: "ECH 2",
        cols: 20,
        rows: 5,
        input: b"abcdef\x1b[1;3H\x1b[2X",
        screen: &["ab  ef"],
        cursor: (2, 0),
    },
    // DECSTBM 2;4: LF on the region's bottom row scrolls only rows 2-4; row 5 stays put.
    ScreenCase {
        name: "DECSTBM 2;4 LF",
        cols: 20,
        rows: 5,
        input: b"A\r\nB\r\nC\r\nD\r\nE\x1b[2;4r\x1b[4;1H\n",
        screen: &["A", "C", "D", "", "E"],
        cursor: (0, 3),
    },
    // Autowrap (DECAWM on, the default): a character at the last column of a full row starts a
    // new row.
    ScreenCase {
        name: "autowrap at the last column",
        cols: 10,
        rows: 4,
        input: b"0123456789X",
        screen: &["0123456789", "X"],
        cursor: (1, 1),
    },
    // DECAWM off: the cursor stays on the last column and each new character overwrites it.
    ScreenCase {
        name: "DECAWM off",
        cols: 10,
        rows: 4,
        input: b"\x1b[?7l0123456789ab",
        screen: &["012345678b"],
        cursor: (9, 0),
    },
    // A CJK character is a two-column cell; the cursor moves two columns.
    ScreenCase {
        name: "wide CJK cell",
        cols: 20,
        rows: 5,
        input: "漢".as_bytes(),
        screen: &["漢"],
        cursor: (2, 0),
    },
    // A combining mark joins the preceding character into one cell (no extra column).
    ScreenCase {
        name: "combining mark in one cell",
        cols: 20,
        rows: 5,
        input: "e\u{301}".as_bytes(),
        screen: &["e\u{301}"],
        cursor: (1, 0),
    },
    // Alternative screen 1049: leaving it restores the primary screen and the cursor.
    ScreenCase {
        name: "alt screen 1049 restores the primary",
        cols: 20,
        rows: 5,
        input: b"PRIMARY\x1b[?1049hALT\x1b[?1049l",
        screen: &["PRIMARY"],
        cursor: (7, 0),
    },
    // DECSC / DECRC: the saved cursor comes back after a move and some output.
    ScreenCase {
        name: "DECSC then DECRC",
        cols: 20,
        rows: 5,
        input: b"AB\x1b7\x1b[3;3HCD\x1b8",
        screen: &["AB", "", "  CD"],
        cursor: (2, 0),
    },
];

#[test]
fn screen_and_cursor_conformance() {
    for case in SCREEN_CASES {
        let snapshot = snapshot_of(case.cols, case.rows, case.input);
        check(&snapshot, case.name, case.screen, case.cursor);
    }
}

#[test]
fn sgr_and_cell_shape_conformance() {
    // SGR 1;7: bold and inverse on the cell, without touching the other attributes.
    let snapshot = snapshot_of(20, 5, b"\x1b[1;7mX");
    let style = snapshot.row_data[0].cells[0].style;
    assert!(style.bold, "SGR 1;7: bold is not set");
    assert!(style.inverse, "SGR 1;7: reverse is not set");
    assert!(
        !style.italic && style.underline == Underline::None,
        "SGR 1;7: extra attributes"
    );

    // SGR 38;5;123: an indexed colour resolves through the palette to palette[123].
    let snapshot = snapshot_of(20, 5, b"\x1b[38;5;123mX");
    let expected = snapshot.colors.palette[123];
    assert_eq!(
        snapshot.row_data[0].cells[0].style.fg,
        Some(expected),
        "SGR 256: foreground is not palette[123]"
    );

    // SGR 38;2 / 48;2: 24-bit foreground and background pass through unchanged.
    let snapshot = snapshot_of(20, 5, b"\x1b[38;2;1;2;3;48;2;4;5;6mX");
    let style = snapshot.row_data[0].cells[0].style;
    assert_eq!(
        style.fg,
        Some(Rgb { r: 1, g: 2, b: 3 }),
        "SGR truecolor: foreground"
    );
    assert_eq!(
        style.bg,
        Some(Rgb { r: 4, g: 5, b: 6 }),
        "SGR truecolor: background"
    );

    // A wide character is one two-column cell; the trailing half is not a cell of its own.
    let snapshot = snapshot_of(20, 5, "漢".as_bytes());
    let cells = &snapshot.row_data[0].cells;
    assert_eq!(cells[0].text, "漢", "wide cell: text");
    assert_eq!(cells[0].width, 2, "wide cell: width");
    assert!(
        cells.iter().all(|cell| cell.width > 0),
        "wide cell: a zero-width tail reached the snapshot"
    );

    // "e" plus U+0301 is a single grapheme cluster in a single one-column cell.
    let snapshot = snapshot_of(20, 5, "e\u{301}".as_bytes());
    let cells = &snapshot.row_data[0].cells;
    assert_eq!(cells[0].text, "e\u{301}", "combining mark: cluster text");
    assert_eq!(cells[0].width, 1, "combining mark: width");
    assert!(
        cells[1].text.is_empty(),
        "combining mark: the mark took a second cell"
    );
}

#[test]
fn underlines_and_bar_cursor_survive_renderer_acknowledgement() {
    let mut engine = Engine::new(20, 5, None, (8, 16)).expect("engine");
    engine.feed(b"\x1b[4mA\x1b[24mB\x1b[5 q");
    let drawn = engine.snapshot().expect("frame");
    assert_ne!(drawn.damage, Damage::Clean);
    assert_eq!(
        drawn.row_data[0].cells[0].style.underline,
        Underline::Single
    );
    assert_eq!(drawn.row_data[0].cells[1].style.underline, Underline::None);
    assert_eq!(drawn.cursor.shape, CursorShape::Bar);
    assert!(drawn.cursor.blinking);

    engine.clean().expect("acknowledge drawn frame");
    let unchanged = engine.snapshot().expect("unchanged frame");
    assert_eq!(unchanged.damage, Damage::Clean);
    assert_eq!(unchanged.row_data, drawn.row_data);
    assert_eq!(unchanged.cursor, drawn.cursor);

    engine.feed(b"\x1b[6 qC");
    let changed = engine.snapshot().expect("updated frame");
    assert_ne!(changed.damage, Damage::Clean);
    assert_eq!(row_text(&changed, 0), "ABC");
    assert_eq!(changed.cursor.shape, CursorShape::Bar);
    assert!(!changed.cursor.blinking);
}

#[test]
fn modes_events_and_key_encoding_conformance() {
    // OSC 0 sets the title, reported as a drained event.
    let mut engine = Engine::new(20, 5, None, (8, 16)).expect("engine");
    engine.feed(b"\x1b]0;vt conformance\x07");
    assert!(
        engine
            .events()
            .contains(&EngineEvent::TitleChanged("vt conformance".into())),
        "OSC 0: no TitleChanged event"
    );

    // DECSET 2004 switches bracketed paste on and DECRST 2004 switches it off.
    engine.feed(b"\x1b[?2004h");
    assert!(engine.bracketed_paste(), "DECSET 2004: bracketed paste off");
    engine.feed(b"\x1b[?2004l");
    assert!(
        !engine.bracketed_paste(),
        "DECRST 2004: bracketed paste still on"
    );

    // DECCKM: the application cursor mode changes the arrow key encoding.
    let up = KeyInput {
        key: Key::ArrowUp,
        ..KeyInput::default()
    };
    assert_eq!(
        engine.encode_key(&up).expect("encode"),
        b"\x1b[A",
        "DECCKM off: normal cursor keys"
    );
    engine.feed(b"\x1b[?1h");
    assert_eq!(
        engine.encode_key(&up).expect("encode"),
        b"\x1bOA",
        "DECCKM on: application cursor keys"
    );
    engine.feed(b"\x1b[?1l");
    assert_eq!(
        engine.encode_key(&up).expect("encode"),
        b"\x1b[A",
        "DECCKM reset: normal cursor keys again"
    );

    // 1049 enters the alternate screen and leaves it for the primary one.
    engine.feed(b"\x1b[?1049h");
    assert!(
        engine.alternate_screen(),
        "DECSET 1049: no alternate screen"
    );
    engine.feed(b"\x1b[?1049l");
    assert!(
        !engine.alternate_screen(),
        "DECRST 1049: still on the alternate screen"
    );
}
