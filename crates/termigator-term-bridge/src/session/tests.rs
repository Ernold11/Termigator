use super::*;

/// The Control key: Qt's MetaModifier on macOS (see qt_mods_for).
const CTRL_KEY: u32 = if cfg!(target_os = "macos") {
    0x1000_0000
} else {
    0x0400_0000
};

#[test]
fn binary_snapshot_has_the_documented_header_and_arena() {
    let mut engine = SessionEngine::new(10, 3, None).expect("engine");
    engine.feed(b"hello");
    let bytes = engine.snapshot_binary();
    assert!(bytes.len() > 20);
    assert_eq!(&bytes[0..4], &0x4753_5031u32.to_be_bytes());
    assert_eq!(u16::from_be_bytes([bytes[4], bytes[5]]), 10);
    assert_eq!(u16::from_be_bytes([bytes[6], bytes[7]]), 3);
    assert!(bytes.windows(5).any(|w| w == b"hello"));
}

#[test]
fn binary_snapshot_keeps_the_columns_a_prompt_skips_with_cursor_movement() {
    let mut engine = SessionEngine::new(20, 2, None).expect("engine");
    // A shell's right prompt: CSI 10 C jumps over empty cells before printing.
    engine.feed(b"L> %\x1b[10C[right]");
    let bytes = engine.snapshot_binary();
    let mut at = 34; // header (see snapshot_binary's layout)
    let mut cells = Vec::new();
    for _ in 0..2 {
        let count =
            u32::from_be_bytes([bytes[at + 1], bytes[at + 2], bytes[at + 3], bytes[at + 4]]);
        at += 5;
        for _ in 0..count {
            let x = u16::from_be_bytes([bytes[at], bytes[at + 1]]);
            let mut p = at + 5;
            let has_fg = bytes[p];
            p += 1 + usize::from(has_fg != 0) * 3;
            let has_bg = bytes[p];
            p += 1 + usize::from(has_bg != 0) * 3;
            let off =
                u32::from_be_bytes([bytes[p], bytes[p + 1], bytes[p + 2], bytes[p + 3]]) as usize;
            let len = u16::from_be_bytes([bytes[p + 4], bytes[p + 5]]) as usize;
            at = p + 6;
            cells.push((x, off, len));
        }
    }
    let arena = &bytes[at..];
    let texts: Vec<(u16, String)> = cells
        .iter()
        .map(|(x, off, len)| {
            (
                *x,
                String::from_utf8_lossy(&arena[*off..*off + *len]).to_string(),
            )
        })
        .collect();
    // "L> %" is 4 cells, so the CSI 10 C gap puts the next glyph in column 14.
    assert!(
        texts.iter().any(|(x, text)| text == "[" && *x == 14),
        "{texts:?}"
    );
}

#[test]
fn konsole_scheme_sets_defaults_and_the_ansi_palette() {
    let mut engine = SessionEngine::new(20, 4, None).expect("engine");
    let ini = konsole::parse_ini(
        "[Background]\nColor=35,38,39\n[Foreground]\nColor=252,252,252\n\
             [Color1]\nColor=237,21,21\n[Color1Intense]\nColor=192,57,43\n",
    )
    .expect("ini");
    assert!(engine.apply_ini(&ini));
    let snapshot = engine.engine.snapshot().expect("snapshot");
    assert_eq!(
        snapshot.colors.background,
        Rgb {
            r: 35,
            g: 38,
            b: 39
        }
    );
    assert_eq!(
        snapshot.colors.foreground,
        Rgb {
            r: 252,
            g: 252,
            b: 252
        }
    );
    assert_eq!(
        snapshot.colors.palette[1],
        Rgb {
            r: 237,
            g: 21,
            b: 21
        }
    );
    assert_eq!(
        snapshot.colors.palette[9],
        Rgb {
            r: 192,
            g: 57,
            b: 43
        }
    );
}

/// Every Ctrl+letter (and the punctuation that makes C0 bytes) reaches the program as its
/// control byte, with the text Qt really sends (the byte itself): Ctrl+D ends a session,
/// Ctrl+Z suspends, Ctrl+R searches history, k9s/vim/tmux use many of them.
#[test]
fn every_ctrl_key_sends_its_control_byte() {
    let ctrl = CTRL_KEY;
    let mut engine = SessionEngine::new(20, 4, None).expect("engine");
    for (i, letter) in (b'A'..=b'Z').enumerate() {
        let byte = u8::try_from(i + 1).expect("1..=26");
        let text = char::from(byte).to_string();
        assert_eq!(
            engine.encode_qt_key(i32::from(letter), ctrl, &text),
            vec![byte],
            "Ctrl+{}",
            char::from(letter)
        );
        // The same with Shift held (Qt still sends the byte).
        assert_eq!(
            engine.encode_qt_key(i32::from(letter), ctrl | 0x0200_0000, &text),
            vec![byte],
            "Ctrl+Shift+{}",
            char::from(letter)
        );
    }
    for (key, text, byte) in [
        (0x20, "\0", 0x00),
        (0x5b, "\x1b", 0x1b),
        (0x5c, "\x1c", 0x1c),
        (0x5d, "\x1d", 0x1d),
        (0x5e, "\x1e", 0x1e),
        (0x5f, "\x1f", 0x1f),
    ] {
        assert_eq!(
            engine.encode_qt_key(key, ctrl, text),
            vec![byte],
            "Ctrl+key {key:#x}"
        );
    }
}

#[test]
fn macos_control_key_is_ctrl_and_command_is_super() {
    let (control, meta) = (0x0400_0000, 0x1000_0000);
    let linux = qt_mods_for(control, false);
    assert!(linux.ctrl && !linux.super_key);
    let mac_control_key = qt_mods_for(meta, true);
    assert!(mac_control_key.ctrl && !mac_control_key.super_key);
    let mac_command = qt_mods_for(control, true);
    assert!(mac_command.super_key && !mac_command.ctrl);
}

#[test]
fn qt_keymapper_handles_text_modifiers_and_special_keys() {
    let mut engine = SessionEngine::new(20, 4, None).expect("engine");
    // Ctrl+C is a control byte, not the letter.
    assert_eq!(engine.encode_qt_key(0x43, CTRL_KEY, "c"), b"\x03");
    // Qt delivers the control byte itself as the event text for Ctrl+letter.
    assert_eq!(engine.encode_qt_key(0x43, CTRL_KEY, "\x03"), b"\x03");
    assert_eq!(engine.encode_qt_key(0x44, CTRL_KEY, "\x04"), b"\x04");
    assert_eq!(engine.encode_qt_key(0x5a, CTRL_KEY, "\x1a"), b"\x1a");
    // Lowercase and uppercase letters keep the user's text.
    assert_eq!(engine.encode_qt_key(0x41, 0, "a"), b"a");
    assert_eq!(engine.encode_qt_key(0x41, 0x0200_0000, "A"), b"A");
    // Special keys come from the application-cursor table after the mode is set.
    assert_eq!(engine.encode_qt_key(0x0100_0013, 0, ""), b"\x1b[A");
    engine.feed(b"\x1b[?1h");
    assert_eq!(engine.encode_qt_key(0x0100_0013, 0, ""), b"\x1bOA");
    // Return and backward delete.
    assert_eq!(engine.encode_qt_key(0x0100_0004, 0, "\r"), b"\r");
    assert_eq!(engine.encode_qt_key(0x0100_0003, 0, ""), b"\x7f");
    // Tab and Escape arrive with a control character as text and still encode as themselves.
    assert_eq!(engine.encode_qt_key(0x0100_0001, 0, "\t"), b"\t");
    assert_eq!(engine.encode_qt_key(0x0100_0000, 0, "\x1b"), b"\x1b");
}

#[test]
fn screen_selection_spans_rows_scrolled_out_of_view() {
    let mut engine = SessionEngine::new(10, 3, Some(100)).expect("engine");
    for i in 0..20 {
        engine.feed(format!("row{i:02}\r\n").as_bytes());
    }
    // The drag starts at the end of the top visible row, then the view scrolls up by five rows
    // and the pointer reaches the start of the new top row.
    let top = engine.scrollbar_offset();
    engine.scroll(-5);
    assert_eq!(engine.scrollbar_offset(), top - 5);
    engine.select_screen(4, top, 0, engine.scrollbar_offset(), false);
    let text = engine.selected_text();
    let rows: Vec<&str> = text.lines().map(str::trim_end).collect();
    let first = format!("row{:02}", top - 5);
    let last = format!("row{top:02}");
    assert_eq!(rows.first().copied(), Some(first.as_str()), "{text:?}");
    assert_eq!(rows.last().copied(), Some(last.as_str()), "{text:?}");
    assert_eq!(rows.len(), 6, "{text:?}");
}

#[test]
fn a_drag_reports_the_held_button_to_a_program_tracking_buttons() {
    // vim with 'mouse=a', tmux, mc: button-event tracking (DECSET 1002) reports motion only
    // while a button is held, so a drag must carry the button (Qt's `buttons()` mask).
    const CELL: u32 = (8 << 16) | 16;
    const MOTION: i32 = 2;
    let mut engine = SessionEngine::new(20, 5, None).expect("engine");
    engine.feed(b"\x1b[?1002h\x1b[?1006h");
    // Each motion in another cell: one in the cell of the last report is not sent again.
    assert_eq!(
        engine.encode_mouse(3, 1, 1, MOTION, 0, CELL),
        b"\x1b[<32;4;2M"
    );
    assert_eq!(
        engine.encode_mouse(4, 1, 4, MOTION, 0, CELL),
        b"\x1b[<33;5;2M"
    );
    assert_eq!(
        engine.encode_mouse(5, 1, 2, MOTION, 0, CELL),
        b"\x1b[<34;6;2M"
    );
    // Left and right held: the lowest button, as xterm reports it.
    assert_eq!(
        engine.encode_mouse(6, 1, 1 | 2, MOTION, 0, CELL),
        b"\x1b[<32;7;2M"
    );
    // A plain move without a button is not reported in this mode…
    assert!(engine.encode_mouse(7, 1, 0, MOTION, 0, CELL).is_empty());
    // …and is "no button" (3 + 32) when the program tracks every motion (DECSET 1003).
    engine.feed(b"\x1b[?1003h");
    assert_eq!(
        engine.encode_mouse(7, 1, 0, MOTION, 0, CELL),
        b"\x1b[<35;8;2M"
    );
}

/// The bytes the emulator wrote back to the program (`pty` events), concatenated.
fn replies(engine: &mut SessionEngine) -> String {
    let events: Value = serde_json::from_str(&engine.events_json()).expect("events");
    events
        .as_array()
        .expect("list")
        .iter()
        .filter(|e| e["t"] == "pty")
        .map(|e| {
            let hex = e["d"].as_str().expect("hex");
            (0..hex.len())
                .step_by(2)
                .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).expect("byte") as char)
                .collect::<String>()
        })
        .collect()
}

#[test]
fn pixel_size_reports_use_the_cell_size_of_the_view() {
    // CSI 16 t (cell size) and CSI 14 t (text area) are what image tools (chafa, sixel, the
    // kitty protocol) size their output by: the real font, not a fixed 8×16.
    let mut engine = SessionEngine::new(20, 5, None).expect("engine");
    engine.resize(20, 5, 10, 22);
    engine.feed(b"\x1b[16t");
    assert_eq!(replies(&mut engine), "\x1b[6;22;10t");
    engine.feed(b"\x1b[14t");
    assert_eq!(replies(&mut engine), "\x1b[4;110;200t");
    // A new font size (zoom) at the same number of cells still changes the pixels.
    engine.resize(20, 5, 12, 26);
    engine.feed(b"\x1b[16t");
    assert_eq!(replies(&mut engine), "\x1b[6;26;12t");
}

#[test]
fn shift_tab_and_ctrl_at_reach_the_program() {
    let mut engine = SessionEngine::new(20, 4, None).expect("engine");
    // Qt's Shift+Tab is Key_Backtab with Shift (xkb ISO_Left_Tab); some paths drop the Shift.
    assert_eq!(
        engine.encode_qt_key(0x0100_0002, 0x0200_0000, ""),
        b"\x1b[Z"
    );
    assert_eq!(engine.encode_qt_key(0x0100_0002, 0, ""), b"\x1b[Z");
    assert_eq!(
        engine.encode_qt_key(0x0100_0001, 0x0200_0000, "\t"),
        b"\x1b[Z"
    );
    // Ctrl+@ (Ctrl+Shift+2 on a US layout) is NUL, like Ctrl+Space.
    assert_eq!(engine.encode_qt_key(0x40, 0x0600_0000, ""), b"\0");
}

#[test]
fn shift_page_keys_page_the_scrollback_and_typing_returns_to_the_bottom() {
    const SHIFT: u32 = 0x0200_0000;
    const PAGE_UP: i32 = 0x0100_0016;
    const PAGE_DOWN: i32 = 0x0100_0017;
    let mut engine = SessionEngine::new(10, 5, Some(100)).expect("engine");
    for i in 0..50 {
        engine.feed(format!("row{i:02}\r\n").as_bytes());
    }
    let bottom = engine.scrollbar_offset();
    // A page is the screen less one row, and nothing reaches the program.
    assert!(engine.encode_qt_key(PAGE_UP, SHIFT, "").is_empty());
    assert_eq!(engine.scrollbar_offset(), bottom - 4);
    assert!(engine.encode_qt_key(PAGE_UP, SHIFT, "").is_empty());
    assert!(engine.encode_qt_key(PAGE_DOWN, SHIFT, "").is_empty());
    assert_eq!(engine.scrollbar_offset(), bottom - 4);
    // Shift alone sends nothing and stays; a letter goes to the program and back to the bottom.
    assert!(engine.encode_qt_key(0x0100_0020, SHIFT, "").is_empty());
    assert_eq!(engine.scrollbar_offset(), bottom - 4);
    assert_eq!(engine.encode_qt_key(0x41, 0, "a"), b"a");
    assert_eq!(engine.scrollbar_offset(), bottom);
    // So does a paste.
    engine.scroll(-3);
    assert_eq!(engine.paste("x"), b"x");
    assert_eq!(engine.scrollbar_offset(), bottom);
    // Plain PgUp, and Shift+PgUp on the alternate screen (no scrollback), are the program's.
    assert_eq!(engine.encode_qt_key(PAGE_UP, 0, ""), b"\x1b[5~");
    engine.feed(b"\x1b[?1049h");
    assert_eq!(engine.encode_qt_key(PAGE_UP, SHIFT, ""), b"\x1b[5;2~");
}

#[test]
fn every_builtin_scheme_defines_all_colours_and_applies() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("color-schemes");
    let mut count = 0;
    for entry in std::fs::read_dir(&dir).expect("color-schemes") {
        let path = entry.expect("entry").path();
        if path.extension().is_none_or(|ext| ext != "colorscheme") {
            continue;
        }
        let text = std::fs::read_to_string(&path).expect("read");
        let ini = konsole::parse_ini(&text).expect("ini");
        let mut sections = vec!["Background".to_owned(), "Foreground".to_owned()];
        for i in 0..8 {
            sections.push(format!("Color{i}"));
            sections.push(format!("Color{i}Intense"));
        }
        for section in &sections {
            let value = ini.get(section, "Color").unwrap_or_default();
            assert!(
                parse_rgb(value).is_some(),
                "{path:?} [{section}] = {value:?}"
            );
        }
        let mut engine = SessionEngine::new(20, 4, None).expect("engine");
        assert!(engine.set_scheme_text(&text), "{path:?}");
        count += 1;
    }
    assert!(count >= 17, "only {count} schemes");
}

#[test]
fn qt_function_insert_and_arrow_keys_send_their_own_sequences() {
    let mut engine = SessionEngine::new(20, 3, None).expect("engine");
    let f = 0x0100_0030;
    for (key, want) in [
        (f, "\x1bOP"),
        (f + 1, "\x1bOQ"),
        (f + 2, "\x1bOR"),
        (f + 3, "\x1bOS"),
        (f + 4, "\x1b[15~"),
        (f + 5, "\x1b[17~"),
        (f + 6, "\x1b[18~"),
        (f + 7, "\x1b[19~"),
        (f + 8, "\x1b[20~"),
        (f + 9, "\x1b[21~"),
        (f + 10, "\x1b[23~"),
        (f + 11, "\x1b[24~"),
        (0x0100_0006, "\x1b[2~"),
        (0x0100_0014, "\x1b[C"),
        (0x0100_0015, "\x1b[B"),
    ] {
        let got = engine.encode_qt_key(key, 0, "");
        assert_eq!(String::from_utf8_lossy(&got), want, "{key:#x}");
    }
}

#[test]
fn wheel_buttons_are_reported_and_unknown_buttons_are_not() {
    let mut engine = SessionEngine::new(20, 3, None).expect("engine");
    engine.feed(b"\x1b[?1000h\x1b[?1006h");
    let cell = 8 << 16 | 16;
    assert_eq!(engine.encode_mouse(0, 0, 8, 0, 0, cell), b"\x1b[<64;1;1M");
    assert_eq!(engine.encode_mouse(0, 0, 16, 0, 0, cell), b"\x1b[<65;1;1M");
    // The view passes 0 for the side buttons: nothing goes to the program.
    assert_eq!(engine.encode_mouse(1, 0, 0, 0, 0, cell), b"");
    assert_eq!(engine.encode_mouse(1, 0, 0, 1, 0, cell), b"");
}

#[test]
fn a_paste_follows_the_mode_and_shows_the_bottom() {
    let mut engine = SessionEngine::new(20, 3, None).expect("engine");
    for _ in 0..10 {
        engine.feed(b"line\r\n");
    }
    engine.scroll(-5);
    let scrolled = engine.scrollbar_offset();
    assert_eq!(engine.paste("a\nb"), b"a\rb");
    assert!(engine.scrollbar_offset() > scrolled);
    assert_eq!(
        engine.scrollbar_offset() + engine.scrollbar_len(),
        engine.scrollbar_total()
    );
    engine.feed(b"\x1b[?2004h");
    assert!(engine.bracketed_paste());
    assert_eq!(engine.paste("a\nb"), b"\x1b[200~a\nb\x1b[201~");
    assert!(SessionEngine::paste_is_safe("ls"));
    assert!(!SessionEngine::paste_is_safe("ls\nrm x"));
}

#[test]
fn scrollbar_json_follows_the_engine() {
    let mut engine = SessionEngine::new(20, 3, Some(100)).expect("engine");
    for _ in 0..10 {
        engine.feed(b"line\r\n");
    }
    let bar: Value = serde_json::from_str(&engine.scrollbar_json()).expect("json");
    assert_eq!(bar["len"], 3);
    assert_eq!(bar["total"], engine.scrollbar_total());
    assert_eq!(bar["offset"], engine.scrollbar_offset());
}

#[test]
fn clipboard_and_notification_events_reach_qml_as_json() {
    let mut engine = SessionEngine::new(20, 3, None).expect("engine");
    engine.feed(b"\x1b]52;c;aGVsbG8=\x07\x1b]777;notify;Build;done\x07");
    let events: Value = serde_json::from_str(&engine.events_json()).expect("json");
    assert_eq!(
        events,
        json!([
            {"t": "clip", "sel": false, "v": "hello"},
            {"t": "notify", "v": "Build\ndone"},
        ])
    );
}

#[test]
fn snapshots_carry_the_cursor_shape_and_cell_colours() {
    let mut engine = SessionEngine::new(10, 2, None).expect("engine");
    engine.feed(b"\x1b[38;2;1;2;3m\x1b[48;2;4;5;6mx");
    let snapshot: Value = serde_json::from_str(&engine.snapshot_json()).expect("json");
    let cell = &snapshot["rows_data"][0]["c"][0];
    assert_eq!(
        (&cell["f"], &cell["b"]),
        (&json!([1, 2, 3]), &json!([4, 5, 6]))
    );
    // DECSCUSR 2, 4, 6: block, underline, bar.
    for (decscusr, shape) in [(2, 0), (4, 2), (6, 1)] {
        engine.feed(format!("\x1b[{decscusr} q").as_bytes());
        let snapshot: Value = serde_json::from_str(&engine.snapshot_json()).expect("json");
        assert_eq!(snapshot["cursor"]["shape"], shape);
        // Byte 13 of the binary header is the cursor shape.
        assert_eq!(engine.snapshot_binary()[13], shape);
    }
}

#[test]
fn a_missing_or_colourless_scheme_is_refused() {
    let mut engine = SessionEngine::new(10, 2, None).expect("engine");
    assert!(!engine.set_scheme("no-such-scheme-tg"));
    assert!(!engine.set_scheme_text("[General]\nDescription=x\n"));
}
