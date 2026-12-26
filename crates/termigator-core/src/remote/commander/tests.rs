//! The route rules of Commander C3.1, one test per rule.

use super::*;

fn computer(dir: &[u8]) -> Side {
    Side {
        place: Place::Computer,
        dir: dir.to_vec(),
    }
}

fn host(key: &str, dir: &[u8]) -> Side {
    Side {
        place: Place::Host {
            key: key.to_owned(),
        },
        dir: dir.to_vec(),
    }
}

fn item(name: &[u8], is_dir: bool) -> Item {
    Item {
        name: name.to_vec(),
        is_dir,
    }
}

fn file(name: &[u8]) -> Item {
    item(name, false)
}

/// Rule 1: nothing selected.
#[test]
fn rule1_nothing_selected() {
    let a = computer(b"/a");
    let b = computer(b"/b");
    for op in [Op::Copy, Op::Move] {
        assert_eq!(
            route(&a, &b, op, &[]),
            Err("Nothing is selected.".to_owned())
        );
    }
}

/// Rule 2: host to the same host is one on-host job; another host is a relay.
#[test]
fn rule2_host_to_same_host_or_another_host() {
    let from = host("h1", b"/r/a");
    let to = host("h1", b"/r/b/");
    let items = [file(b"x.txt"), item(b"d", true)];
    assert_eq!(
        route(&from, &to, Op::Copy, &items),
        Ok(Route::OnHost {
            moving: false,
            sources: vec![b"/r/a/x.txt".to_vec(), b"/r/a/d".to_vec()],
            target: b"/r/b/".to_vec(),
        })
    );
    assert_eq!(
        route(&from, &to, Op::Move, &items),
        Ok(Route::OnHost {
            moving: true,
            sources: vec![b"/r/a/x.txt".to_vec(), b"/r/a/d".to_vec()],
            target: b"/r/b/".to_vec(),
        })
    );
    // Same folder on the same host is still refused.
    assert_eq!(
        route(&from, &host("h1", b"/r/a/"), Op::Copy, &[file(b"x")]),
        Err("Both sides show the same folder.".to_owned())
    );
    // Invalid names are refused before any route is made.
    for op in [Op::Copy, Op::Move] {
        let verb = if op == Op::Copy { "copied" } else { "moved" };
        assert_eq!(
            route(&from, &to, op, &[file(b"..")]),
            Err(format!("\"..\" cannot be {verb}."))
        );
    }
    // Two different hosts go through this computer as a relay (C4.2).
    assert_eq!(
        route(
            &host("h1", b"/r/a"),
            &host("h2", b"/r/b"),
            Op::Copy,
            &[file(b"x")]
        ),
        Ok(Route::Relay {
            moving: false,
            steps: vec![Step {
                source: b"/r/a/x".to_vec(),
                target: b"/r/b/x".to_vec(),
                is_dir: false,
            }],
        })
    );
}

/// Rule 2 / rule 8: a relay keeps the item order, both full paths and refuses a move whole
/// when a source file cannot be moved safely (a backslash or spaces at its ends).
#[test]
fn relay_steps_and_unsafe_moves() {
    let from = host("h1", b"/r/a/");
    let to = host("h2", b"/r/b");
    let items = [file(b"x.txt"), item(b"d", true)];
    assert_eq!(
        route(&from, &to, Op::Copy, &items),
        Ok(Route::Relay {
            moving: false,
            steps: vec![
                Step {
                    source: b"/r/a/x.txt".to_vec(),
                    target: b"/r/b/x.txt".to_vec(),
                    is_dir: false,
                },
                Step {
                    source: b"/r/a/d".to_vec(),
                    target: b"/r/b/d".to_vec(),
                    is_dir: true,
                },
            ],
        })
    );
    assert_eq!(
        route(&from, &to, Op::Move, &items),
        Ok(Route::Relay {
            moving: true,
            steps: vec![
                Step {
                    source: b"/r/a/x.txt".to_vec(),
                    target: b"/r/b/x.txt".to_vec(),
                    is_dir: false,
                },
                Step {
                    source: b"/r/a/d".to_vec(),
                    target: b"/r/b/d".to_vec(),
                    is_dir: true,
                },
            ],
        })
    );
    assert_eq!(
        route(&from, &to, Op::Move, &[file(b"ok"), file(b"bad\\")]),
        Err("\"bad\\\" cannot be moved.".to_owned())
    );
    assert_eq!(
        route(&from, &to, Op::Move, &[file(b"bad ")]),
        Err(if cfg!(windows) {
            "\"bad \" cannot be moved.".to_owned()
        } else {
            "\"bad \" cannot be moved safely (spaces at its ends, a backslash or ~). Copy it instead."
                .to_owned()
        })
    );
    // A copy of a backslash name is refused too (a relay writes locally).
    assert_eq!(
        route(&from, &to, Op::Copy, &[file(b"bad\\")]),
        Err("\"bad\\\" cannot be copied.".to_owned())
    );
    // The target path is not checked for a move: the source host is what gets deleted.
    assert!(
        route(
            &host("h1", b"/r/a"),
            &host("h2", b"/r/b "),
            Op::Move,
            &[file(b"x")]
        )
        .is_ok()
    );
}

/// Rule 3: both sides show the same folder, trailing slashes ignored; `/` stays `/`.
#[test]
fn rule3_same_folder() {
    for (from, to) in [
        (computer(b"/a/"), computer(b"/a")),
        (computer(b"/a//"), computer(b"/a/")),
        (computer(b"/"), computer(b"///")),
    ] {
        assert_eq!(
            route(&from, &to, Op::Copy, &[file(b"x")]),
            Err("Both sides show the same folder.".to_owned())
        );
    }
    assert!(
        route(
            &computer(b"/a"),
            &computer(b"/a/b"),
            Op::Copy,
            &[file(b"x")]
        )
        .is_ok()
    );
}

/// Rule 3 on Windows panel paths: both separators and drive letter case spell the same folder.
#[test]
fn rule3_same_folder_windows_spellings() {
    for (from, to) in [
        (computer(br"C:\a"), computer(b"C:/a")),
        (computer(b"C:\\a\\"), computer(b"C:/a/")),
        (computer(br"C:\a"), computer(br"c:\a")),
        (host("w", b"/C:/r/a"), host("w", b"/c:/r/a/")),
        (computer(br"\\srv\share\a"), computer(b"//srv/share/a")),
        (computer(br"C:\"), computer(b"C:/")),
    ] {
        for op in [Op::Copy, Op::Move] {
            assert_eq!(
                route(&from, &to, op, &[file(b"x")]),
                Err("Both sides show the same folder.".to_owned()),
                "{from:?} -> {to:?}"
            );
        }
    }
    assert!(
        route(
            &computer(br"C:\a"),
            &computer(br"C:\a\b"),
            Op::Copy,
            &[file(b"x")]
        )
        .is_ok()
    );
}

/// Copying a file into the folder it is already in is refused on either Windows spelling.
#[test]
fn windows_file_copied_onto_itself_is_refused() {
    for to in [&b"C:/a"[..], b"c:\\a\\"] {
        assert_eq!(
            route(
                &computer(br"C:\a"),
                &computer(to),
                Op::Copy,
                &[file(b"x.txt")]
            ),
            Err("Both sides show the same folder.".to_owned())
        );
    }
}

/// A folder put into itself or into its own subfolder is refused, also with Windows spellings;
/// a sibling with the same name prefix is allowed.
#[test]
fn windows_folder_into_its_own_subfolder_is_refused() {
    let items = [item(b"d", true)];
    for to in [
        &br"C:\a\d"[..],
        b"C:/a/d/sub",
        b"c:\\a\\d\\",
        b"C:\\a\\d\\sub",
    ] {
        for op in [Op::Copy, Op::Move] {
            assert_eq!(
                route(&computer(br"C:\a"), &computer(to), op, &items),
                Err("\"d\" cannot go into itself.".to_owned()),
                "{to:?}"
            );
        }
    }
    assert!(
        route(
            &computer(br"C:\a"),
            &computer(br"C:\a\d2"),
            Op::Move,
            &items
        )
        .is_ok()
    );
    assert!(
        route(
            &host("w", b"/C:/a"),
            &host("w", b"/c:/a/d/sub"),
            Op::Copy,
            &items
        )
        .is_err()
    );
    assert!(
        route(
            &host("w", b"/C:/a"),
            &host("w", b"/C:/a/d/sub"),
            Op::Copy,
            &items
        )
        .is_err()
    );
}

/// Rule 4: names that are empty, placeholders, or carry a slash or NUL are refused.
#[test]
fn rule4_invalid_names() {
    for name in [&b""[..], b".", b"..", b"a/b", b"a\0b"] {
        for (op, verb) in [(Op::Copy, "copied"), (Op::Move, "moved")] {
            let err = route(&computer(b"/a"), &computer(b"/b"), op, &[file(name)]);
            assert_eq!(
                err,
                Err(format!(
                    "\"{}\" cannot be {verb}.",
                    listing::display_name(name)
                ))
            );
        }
    }
    let err = route(&computer(b"/a"), &computer(b"/b"), Op::Move, &[file(b"..")]);
    assert_eq!(err, Err("\"..\" cannot be moved.".to_owned()));
}

/// Rule 4: names that could escape or corrupt a local path are refused on relay and download.
#[test]
fn rule4_unsafe_names_refused_on_relay_and_download() {
    let names: [&[u8]; 5] = [b"..\\..\\x.bat", b"C:x", b"a:b", b"x\x01y", b"x."];
    // `:` and a trailing dot only matter to a Windows computer.
    let names = names
        .into_iter()
        .filter(|n| cfg!(windows) || n.contains(&b'\\') || n.contains(&1));
    for name in names {
        for (op, verb) in [(Op::Copy, "copied"), (Op::Move, "moved")] {
            let expected = || {
                Err(format!(
                    "\"{}\" cannot be {verb}.",
                    listing::display_name(name)
                ))
            };
            assert_eq!(
                route(
                    &host("h1", b"/r/a"),
                    &host("h2", b"/r/b"),
                    op,
                    &[file(name)]
                ),
                expected(),
                "relay {name:?}"
            );
            assert_eq!(
                route(&host("h", b"/r/a"), &computer(b"/tmp"), op, &[file(name)]),
                expected(),
                "download {name:?}"
            );
        }
    }
}

/// Rule 4: a backslash is refused in a name on every system.
#[test]
fn rule4_windows_backslash_in_name() {
    for name in [&b"a\\b"[..], b"..\\x", b"\\"] {
        for (op, verb) in [(Op::Copy, "copied"), (Op::Move, "moved")] {
            let expected = || {
                Err(format!(
                    "\"{}\" cannot be {verb}.",
                    listing::display_name(name)
                ))
            };
            assert_eq!(
                route(&computer(br"C:\a"), &computer(br"C:\b"), op, &[file(name)]),
                expected()
            );
            assert_eq!(
                route(&computer(b"/a"), &computer(br"C:\b"), op, &[file(name)]),
                expected()
            );
            assert_eq!(
                route(&computer(b"/a"), &computer(b"/b"), op, &[file(name)]),
                expected()
            );
        }
    }
}

/// Shift+F5 on Windows: separators in the item name or the new name are refused.
#[test]
fn copy_as_refuses_windows_separators() {
    for bad in [&b"a/b"[..], b"a\\b"] {
        assert_eq!(
            copy_as(&computer(br"C:\a"), &file(b"x.txt"), bad),
            Err("A name cannot contain / or \\.".to_owned()),
            "{bad:?}"
        );
    }
    assert_eq!(
        copy_as(&computer(br"C:\a"), &file(b"a\\b"), b"b.txt"),
        Err("\"a\\b\" cannot be copied.".to_owned())
    );
}

/// Rule 5: computer to computer becomes one local_copy job.
#[cfg(unix)]
#[test]
fn rule5_computer_to_computer() {
    let from = computer(b"/from");
    let to = computer(b"/to");
    let items = [file(b"a.txt"), item(b"d", true)];
    let copy = route(&from, &to, Op::Copy, &items);
    assert_eq!(
        copy,
        Ok(Route::OnComputer {
            operation: local_copy::Operation::Copy,
            sources: vec![PathBuf::from("/from/a.txt"), PathBuf::from("/from/d")],
            target: PathBuf::from("/to"),
        })
    );
    let moved = route(&from, &to, Op::Move, &items);
    assert_eq!(
        moved,
        Ok(Route::OnComputer {
            operation: local_copy::Operation::Move,
            sources: vec![PathBuf::from("/from/a.txt"), PathBuf::from("/from/d")],
            target: PathBuf::from("/to"),
        })
    );
}

/// Rule 6: computer to host uploads each item to the remote folder.
#[cfg(unix)]
#[test]
fn rule6_upload() {
    let r = route(
        &computer(b"/local"),
        &host("h", b"/remote/"),
        Op::Copy,
        &[file(b"a.txt"), item(b"d", true)],
    );
    assert_eq!(
        r,
        Ok(Route::Upload {
            moving: false,
            steps: vec![
                Step {
                    source: b"/local/a.txt".to_vec(),
                    target: b"/remote/a.txt".to_vec(),
                    is_dir: false,
                },
                Step {
                    source: b"/local/d".to_vec(),
                    target: b"/remote/d".to_vec(),
                    is_dir: true,
                },
            ],
        })
    );
    let r = route(
        &computer(b"/local"),
        &host("h", b"/remote"),
        Op::Move,
        &[file(b"a.txt")],
    );
    assert_eq!(
        r,
        Ok(Route::Upload {
            moving: true,
            steps: vec![Step {
                source: b"/local/a.txt".to_vec(),
                target: b"/remote/a.txt".to_vec(),
                is_dir: false,
            }],
        })
    );
}

/// Rule 7: host to computer downloads each item to the local folder.
#[cfg(unix)]
#[test]
fn rule7_download() {
    let r = route(
        &host("h", b"/remote"),
        &computer(b"/local"),
        Op::Copy,
        &[file(b"a.txt"), item(b"d", true)],
    );
    assert_eq!(
        r,
        Ok(Route::Download {
            moving: false,
            steps: vec![
                Step {
                    source: b"/remote/a.txt".to_vec(),
                    target: b"/local/a.txt".to_vec(),
                    is_dir: false,
                },
                Step {
                    source: b"/remote/d".to_vec(),
                    target: b"/local/d".to_vec(),
                    is_dir: true,
                },
            ],
        })
    );
    let r = route(
        &host("h", b"/remote"),
        &computer(b"/local"),
        Op::Move,
        &[file(b"a.txt")],
    );
    assert_eq!(
        r,
        Ok(Route::Download {
            moving: true,
            steps: vec![Step {
                source: b"/remote/a.txt".to_vec(),
                target: b"/local/a.txt".to_vec(),
                is_dir: false,
            }],
        })
    );
}

/// Rule 8: a move between computer and host is refused whole if any step is unsafe.
#[cfg(unix)]
#[test]
fn rule8_unsafe_move_is_refused_whole() {
    let safe_message = |name: &str| {
        format!(
            "\"{name}\" cannot be moved safely (spaces at its ends, a backslash or ~). Copy it instead."
        )
    };
    // Upload: a local path with a trailing space, or under `~`, is not movable.
    assert_eq!(
        route(
            &computer(b"/local"),
            &host("h", b"/remote"),
            Op::Move,
            &[file(b"a ")]
        ),
        Err(safe_message("a "))
    );
    assert_eq!(
        route(
            &computer(b"~"),
            &host("h", b"/remote"),
            Op::Move,
            &[file(b"a")]
        ),
        Err(safe_message("a"))
    );
    // Download: a remote path with spaces or a backslash is refused as a name.
    assert_eq!(
        route(
            &host("h", b"/remote"),
            &computer(b"/local"),
            Op::Move,
            &[file(b"a ")]
        ),
        Err(if cfg!(windows) {
            "\"a \" cannot be moved.".to_owned()
        } else {
            safe_message("a ")
        })
    );
    assert_eq!(
        route(
            &host("h", b"/remote"),
            &computer(b"/local"),
            Op::Move,
            &[file(b"a\\b")]
        ),
        Err("\"a\\b\" cannot be moved.".to_owned())
    );
    // One bad item rejects the whole selection, without a partial route.
    assert_eq!(
        route(
            &host("h", b"/remote"),
            &computer(b"/local"),
            Op::Move,
            &[file(b"ok"), file(b"bad\\")]
        ),
        Err("\"bad\\\" cannot be moved.".to_owned())
    );
    // A copy has no such check; a backslash upload is movable.
    assert!(
        route(
            &computer(b"/local"),
            &host("h", b"/remote"),
            Op::Copy,
            &[file(b"a ")]
        )
        .is_ok()
    );
    assert!(
        route(
            &computer(b"/local"),
            &host("h", b"/remote"),
            Op::Move,
            &[file(b"a\\b")]
        )
        .is_ok()
    );
}

/// Rule 9: steps follow the order of the selected items.
#[cfg(unix)]
#[test]
fn rule9_steps_keep_item_order() {
    let items = [file(b"b"), file(b"a"), item(b"c", true)];
    let Ok(Route::Upload { steps, .. }) = route(
        &computer(b"/local"),
        &host("h", b"/remote"),
        Op::Copy,
        &items,
    ) else {
        panic!("upload route");
    };
    let names: Vec<_> = steps.into_iter().map(|s| s.target).collect();
    assert_eq!(
        names,
        vec![
            b"/remote/b".to_vec(),
            b"/remote/a".to_vec(),
            b"/remote/c".to_vec()
        ]
    );
    let Ok(Route::Download { steps, .. }) = route(
        &host("h", b"/remote"),
        &computer(b"/local"),
        Op::Copy,
        &items,
    ) else {
        panic!("download route");
    };
    let names: Vec<_> = steps.into_iter().map(|s| s.source).collect();
    assert_eq!(
        names,
        vec![
            b"/remote/b".to_vec(),
            b"/remote/a".to_vec(),
            b"/remote/c".to_vec()
        ]
    );
}

/// Shift+F5: one item copied in its folder under a new name, with plain-name validation.
#[cfg(unix)]
#[test]
fn copy_as_uses_the_same_folder_and_refuses_bad_names() {
    let item = file(b"a.txt");
    assert_eq!(
        copy_as(&computer(b"/from"), &item, b"b.txt"),
        Ok(CopyAs::Computer {
            source: PathBuf::from("/from/a.txt"),
            folder: PathBuf::from("/from"),
            name: std::ffi::OsString::from("b.txt"),
        })
    );
    assert_eq!(
        copy_as(&host("h", b"/r/a/"), &item, b"b.txt"),
        Ok(CopyAs::Host {
            source: b"/r/a/a.txt".to_vec(),
            target: b"/r/a/b.txt".to_vec(),
        })
    );
    assert_eq!(
        copy_as(&host("h", b""), &item, b"b.txt"),
        Err("The host side has not opened a folder yet.".to_owned())
    );
    assert_eq!(
        copy_as(&computer(b"/a"), &item, b""),
        Err("The name is empty.".to_owned())
    );
    for bad in [&b"a/b"[..], b"a\\b", b"a\0b"] {
        assert_eq!(
            copy_as(&computer(b"/a"), &item, bad),
            Err("A name cannot contain / or \\.".to_owned()),
            "{bad:?}"
        );
    }
    for bad in [&b"."[..], b".."] {
        assert_eq!(
            copy_as(&computer(b"/a"), &item, bad),
            Err(format!(
                "\"{}\" is not a usable name.",
                listing::display_name(bad)
            )),
            "{bad:?}"
        );
    }
}

#[cfg(windows)]
mod windows {
    use super::*;
    use std::ffi::OsString;
    use std::path::PathBuf;

    /// Rule 5 on Windows: local sources and target are shown drive paths joined with `\`.
    #[test]
    fn rule5_computer_to_computer_windows() {
        let from = computer(br"C:\from");
        let to = computer(br"C:\to");
        let items = [file(b"a.txt"), item(b"d", true)];
        for (op, operation) in [
            (Op::Copy, local_copy::Operation::Copy),
            (Op::Move, local_copy::Operation::Move),
        ] {
            assert_eq!(
                route(&from, &to, op, &items),
                Ok(Route::OnComputer {
                    operation,
                    sources: vec![PathBuf::from(r"C:\from\a.txt"), PathBuf::from(r"C:\from\d"),],
                    target: PathBuf::from(r"C:\to"),
                })
            );
        }
    }

    /// Rule 6 on Windows: uploads keep the shown local source and join the remote folder.
    #[test]
    fn rule6_upload_windows() {
        let items = [file(b"a.txt"), item(b"d", true)];
        assert_eq!(
            route(
                &computer(br"C:\local"),
                &host("h", b"/remote/"),
                Op::Copy,
                &items,
            ),
            Ok(Route::Upload {
                moving: false,
                steps: vec![
                    Step {
                        source: br"C:\local\a.txt".to_vec(),
                        target: b"/remote/a.txt".to_vec(),
                        is_dir: false,
                    },
                    Step {
                        source: br"C:\local\d".to_vec(),
                        target: b"/remote/d".to_vec(),
                        is_dir: true,
                    },
                ],
            })
        );
        assert_eq!(
            route(
                &computer(br"C:\local"),
                &host("w", b"/C:/remote"),
                Op::Move,
                &[file(b"a.txt")],
            ),
            Ok(Route::Upload {
                moving: true,
                steps: vec![Step {
                    source: br"C:\local\a.txt".to_vec(),
                    target: b"/C:/remote/a.txt".to_vec(),
                    is_dir: false,
                }],
            })
        );
    }

    /// Rule 7 on Windows: downloads land under the shown local folder.
    #[test]
    fn rule7_download_windows() {
        let items = [file(b"a.txt"), item(b"d", true)];
        assert_eq!(
            route(
                &host("h", b"/remote"),
                &computer(br"C:\local"),
                Op::Copy,
                &items,
            ),
            Ok(Route::Download {
                moving: false,
                steps: vec![
                    Step {
                        source: b"/remote/a.txt".to_vec(),
                        target: br"C:\local\a.txt".to_vec(),
                        is_dir: false,
                    },
                    Step {
                        source: b"/remote/d".to_vec(),
                        target: br"C:\local\d".to_vec(),
                        is_dir: true,
                    },
                ],
            })
        );
        assert_eq!(
            route(
                &host("w", b"/C:/remote"),
                &computer(br"C:\local"),
                Op::Move,
                &[file(b"a.txt")],
            ),
            Ok(Route::Download {
                moving: true,
                steps: vec![Step {
                    source: b"/C:/remote/a.txt".to_vec(),
                    target: br"C:\local\a.txt".to_vec(),
                    is_dir: false,
                }],
            })
        );
    }

    /// Rule 8 on Windows: a local trailing space or `~` source refuses the whole move.
    #[test]
    fn rule8_unsafe_move_is_refused_whole_windows() {
        let safe_message = |name: &str| {
            format!(
                "\"{name}\" cannot be moved safely (spaces at its ends, a backslash or ~). Copy it instead."
            )
        };
        assert_eq!(
            route(
                &computer(br"C:\local"),
                &host("h", b"/remote"),
                Op::Move,
                &[file(b"a ")]
            ),
            Err(safe_message("a "))
        );
        assert_eq!(
            route(
                &computer(b"~"),
                &host("h", b"/remote"),
                Op::Move,
                &[file(b"a")]
            ),
            Err(safe_message("a"))
        );
        assert_eq!(
            route(
                &host("h", b"/remote"),
                &computer(br"C:\local"),
                Op::Move,
                &[file(b"a ")]
            ),
            // A download writes on this computer, so the strict name rule refuses it first.
            Err("\"a \" cannot be moved.".to_owned())
        );
        assert_eq!(
            route(
                &host("h", b"/remote"),
                &computer(br"C:\local"),
                Op::Move,
                &[file(b"ok"), file(b"bad ")]
            ),
            Err("\"bad \" cannot be moved.".to_owned())
        );
        assert!(
            route(
                &computer(br"C:\local"),
                &host("h", b"/remote"),
                Op::Copy,
                &[file(b"a ")]
            )
            .is_ok()
        );
        assert!(
            route(
                &computer(br"C:\local"),
                &host("h", b"/remote"),
                Op::Move,
                &[file(b"a")]
            )
            .is_ok()
        );
    }

    /// Rule 9 on Windows: steps keep the item order and both full local and remote paths.
    #[test]
    fn rule9_steps_keep_item_order_windows() {
        let items = [file(b"b"), file(b"a"), item(b"c", true)];
        let Ok(Route::Upload { steps, .. }) = route(
            &computer(br"C:\local"),
            &host("h", b"/remote"),
            Op::Copy,
            &items,
        ) else {
            panic!("upload route");
        };
        let pairs: Vec<_> = steps.into_iter().map(|s| (s.source, s.target)).collect();
        assert_eq!(
            pairs,
            vec![
                (br"C:\local\b".to_vec(), b"/remote/b".to_vec()),
                (br"C:\local\a".to_vec(), b"/remote/a".to_vec()),
                (br"C:\local\c".to_vec(), b"/remote/c".to_vec()),
            ]
        );
        let Ok(Route::Download { steps, .. }) = route(
            &host("h", b"/remote"),
            &computer(br"C:\local"),
            Op::Copy,
            &items,
        ) else {
            panic!("download route");
        };
        let pairs: Vec<_> = steps.into_iter().map(|s| (s.source, s.target)).collect();
        assert_eq!(
            pairs,
            vec![
                (b"/remote/b".to_vec(), br"C:\local\b".to_vec()),
                (b"/remote/a".to_vec(), br"C:\local\a".to_vec()),
                (b"/remote/c".to_vec(), br"C:\local\c".to_vec()),
            ]
        );
    }

    /// Shift+F5 on Windows: local paths are joined with `\`, host paths keep the panel form.
    #[test]
    fn copy_as_uses_the_same_folder_windows() {
        let item = file(b"a.txt");
        assert_eq!(
            copy_as(&computer(br"C:\from"), &item, b"b.txt"),
            Ok(CopyAs::Computer {
                source: PathBuf::from(r"C:\from\a.txt"),
                folder: PathBuf::from(r"C:\from"),
                name: OsString::from("b.txt"),
            })
        );
        assert_eq!(
            copy_as(&host("w", b"/C:/r/a/"), &item, b"b.txt"),
            Ok(CopyAs::Host {
                source: b"/C:/r/a/a.txt".to_vec(),
                target: b"/C:/r/a/b.txt".to_vec(),
            })
        );
        assert_eq!(
            copy_as(&host("w", b""), &item, b"b.txt"),
            Err("The host side has not opened a folder yet.".to_owned())
        );
        assert_eq!(
            copy_as(&computer(br"C:\a"), &item, b""),
            Err("The name is empty.".to_owned())
        );
        for bad in [&b"a/b"[..], b"a\\b", b"a\0b"] {
            assert_eq!(
                copy_as(&computer(br"C:\a"), &item, bad),
                Err("A name cannot contain / or \\.".to_owned()),
                "{bad:?}"
            );
        }
        for bad in [&b"."[..], b".."] {
            assert_eq!(
                copy_as(&computer(br"C:\a"), &item, bad),
                Err(format!(
                    "\"{}\" is not a usable name.",
                    listing::display_name(bad)
                )),
                "{bad:?}"
            );
        }
    }

    /// The local list's Windows panel forms (`/C:/…`, `//server/share`) and the shown folder
    /// given to Commander (`C:\…`, `\\server\share`) name the same places.
    #[test]
    fn windows_native_paths_and_shown_forms_are_the_same_places() {
        use crate::remote::local_list::{from_local, shown_path, to_local};
        use std::path::Path;

        assert_eq!(shown_path(b"/C:/Users/me"), r"C:\Users\me");
        assert_eq!(shown_path(b"//srv/share/x"), r"\\srv\share\x");
        assert_eq!(
            to_local(b"//srv/share/x").expect("unc"),
            Path::new(r"\\srv\share\x")
        );
        assert_eq!(from_local(Path::new(r"\\srv\share\x")), b"//srv/share/x");
        assert_eq!(from_local(Path::new(r"C:\")), b"/C:");
        assert_eq!(
            route(
                &computer(br"C:\Users\me"),
                &computer(b"c:/Users/me/"),
                Op::Copy,
                &[file(b"x")]
            ),
            Err("Both sides show the same folder.".to_owned())
        );
    }
}

#[test]
fn a_host_side_without_a_folder_is_refused() {
    let err = "The host side has not opened a folder yet.".to_owned();
    let items = [file(b"a.txt")];
    assert_eq!(
        route(
            &computer(b"/home/u"),
            &host("u@b:22", b""),
            Op::Copy,
            &items
        ),
        Err(err.clone())
    );
    assert_eq!(
        route(
            &host("u@a:22", b"/srv"),
            &host("u@b:22", b""),
            Op::Move,
            &items
        ),
        Err(err)
    );
}

/// `:` and a trailing dot or space are ordinary names here unless a Windows side is involved.
#[cfg(not(windows))]
#[test]
fn colon_and_trailing_dot_copy_between_posix_sides() {
    for name in [&b"log-10:30.txt"[..], b"x.", b"x "] {
        for from in [host("h1", b"/r/a"), computer(b"/tmp/a")] {
            for to in [host("h2", b"/r/b"), computer(b"/tmp/b")] {
                let got = route(&from, &to, Op::Copy, &[file(name)]);
                assert!(got.is_ok(), "{name:?} {got:?}");
            }
        }
        let got = route(
            &host("h", b"/r"),
            &host("w", b"/C:/in"),
            Op::Copy,
            &[file(name)],
        );
        assert!(got.is_err(), "to Windows {name:?} {got:?}");
    }
}
