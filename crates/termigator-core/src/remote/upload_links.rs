//! `scp -r` into a folder that exists writes through the links inside it, to wherever they point.
//! Before such an upload the host lists the links below the destination ([`list_argv`]) and
//! [`check`] refuses the upload when the sent folder has something under the name of one.
//!
//! shortcut: a link made while scp runs is not seen, nor one whose name differs only by case on a
//! host that ignores case; send the files over SFTP one by one if that ever matters.

use std::path::Path;

use super::listing::{Argv, RemoteOps, cd_target, encoded_sh};
use super::windows;
use crate::platform;
use crate::remote::listing::display_name;

pub(super) const START: &str = "TG-LINKS";
pub(super) const END: &str = "TG-LINKS-END";

/// The command listing the links, and the folders nobody can look into, below the folder `target`
/// (nothing when it is not there): NUL-ended `./` paths between [`START`] and [`END`]. A `target`
/// that is itself a link is followed: its name was in the question about existing items.
pub fn list_argv(ops: &RemoteOps<'_>, target: &[u8]) -> Result<Argv, String> {
    if target.contains(&0) {
        return Err("The path contains a NUL character.".to_owned());
    }
    if ops.windows() {
        return ops.exec_argv(&windows::list_links(target));
    }
    let place = cd_target(target);
    let script = [
        b"printf '%s\\0' ".as_slice(),
        START.as_bytes(),
        b"; if [ -d ",
        &place,
        b" ]; then cd -- ",
        &place,
        b" || exit 1; command -v find >/dev/null || { echo 'find is needed on the server' >&2; exit 3; }; ",
        // Its own errors are hidden below (folders it may not enter), so try the forms first.
        br"tg_end=; for tg_e in + \;; do find . -prune -exec sh -c : sh {} $tg_e >/dev/null 2>&1 && { tg_end=$tg_e; break; }; done; ",
        b"[ -n \"$tg_end\" ] || { echo 'find on the server cannot list the links' >&2; exit 3; }; ",
        br#"find . \( -type l -o -type d \) -exec sh -c 'for p do if [ -L "$p" ] || [ ! -r "$p" ]; then printf "%s\0" "$p"; fi; done' sh {} "$tg_end" 2>/dev/null; fi; printf '%s\0' "#,
        END.as_bytes(),
    ]
    .concat();
    ops.exec_argv(&encoded_sh(&script, b"sh"))
}

/// Whether the folder `local` can be sent, from the output of [`list_argv`].
pub fn check(local: &Path, out: &[u8]) -> Result<(), String> {
    let part = |mark: &str| [mark.as_bytes(), b"\0"].concat();
    let (start, end) = (part(START), part(END));
    // A login script may print something first.
    let listed = out
        .windows(start.len())
        .position(|w| w == start)
        .and_then(|at| out[at + start.len()..].strip_suffix(end.as_slice()))
        .ok_or("Could not read the folder on the server. Nothing was uploaded.")?;
    let mut taken = listed.split(|b| *b == 0).filter(|path| {
        let rest = path.strip_prefix(b"./").unwrap_or(path);
        // Followed, as scp does with links on this computer.
        !path.is_empty() && local.join(platform::os_str_from_bytes(rest)).exists()
    });
    let Some(first) = taken.next() else {
        return Ok(());
    };
    let name = display_name(first.strip_prefix(b"./").unwrap_or(first));
    let more = match taken.count() {
        0 => String::new(),
        n => format!(" (and {n} more)"),
    };
    Err(format!(
        "Nothing was uploaded: “{name}”{more} in the folder on the server is a link, or a folder \
         that cannot be read, so the files could end up somewhere else. Remove it there, or upload \
         to another folder."
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::doc::{Value, load};
    use crate::proto::ssh::Env;
    use crate::remote::listing::marked_windows;
    use std::fs;
    use std::process::Command;

    /// What the host prints for `target`: the command is run here instead of by its ssh server.
    fn on_host(target: &Path) -> Vec<u8> {
        let conn = load("{host: h, user: u}").expect("conn");
        let (conn, path) = if cfg!(windows) {
            let path = format!("/{}", target.display()).replace('\\', "/");
            (marked_windows(&conn), path.into_bytes())
        } else {
            (conn, platform::os_str_bytes(target.as_os_str()).to_vec())
        };
        let argv = list_argv(
            &RemoteOps {
                conn: &conn,
                launch: &Value::Null,
                env: &Env::system(),
            },
            &path,
        )
        .expect("argv");
        let command = String::from_utf8(argv.last().expect("command").clone()).expect("text");
        let mut shell = if cfg!(windows) {
            let mut words = command.split(' ');
            let mut c = Command::new(words.next().expect("powershell"));
            c.args(words);
            c
        } else {
            let mut c = Command::new("sh");
            c.args(["-c", &command]);
            c
        };
        let out = shell.output().expect("run");
        assert!(out.status.success(), "{out:?}");
        out.stdout
    }

    fn link_dir(to: &Path, at: &Path) {
        #[cfg(unix)]
        std::os::unix::fs::symlink(to, at).expect("link");
        // A junction needs no rights on Windows, unlike a symbolic link.
        #[cfg(windows)]
        assert!(
            Command::new("cmd")
                .args(["/c", "mklink", "/J"])
                .args([at, to])
                .status()
                .expect("mklink")
                .success()
        );
    }

    #[test]
    fn a_folder_is_not_sent_through_a_link_inside_the_destination() {
        let dir = tempfile::tempdir().expect("dir");
        let (local, there) = (
            dir.path().join("send/it's"),
            dir.path().join("host/it's [1]"),
        );
        let outside = dir.path().join("outside");
        for d in [local.join("a b/c"), there.join("a b"), outside.clone()] {
            fs::create_dir_all(d).expect("folder");
        }
        fs::write(local.join("a b/c/f"), "x").expect("file");
        assert_eq!(
            check(&local, &on_host(&dir.path().join("not there"))),
            Ok(())
        );
        assert_eq!(check(&local, &on_host(&there)), Ok(()));
        link_dir(&outside, &there.join("a b/other"));
        assert_eq!(
            check(&local, &on_host(&there)),
            Ok(()),
            "nothing sent goes through this link"
        );
        link_dir(&outside, &there.join("a b/c"));
        let why = check(&local, &on_host(&there)).expect_err("through the link");
        assert!(why.contains("“a b/c”"), "{why}");
        // The link the destination itself is was asked about by name; what is below it was not.
        let way = dir.path().join("way");
        link_dir(&there, &way);
        check(&local, &on_host(&way)).expect_err("below a linked folder");
    }

    /// A `find` without `-exec … {} +` (a small BusyBox) lists them one by one; one without
    /// `-exec` stops the upload, which went through the links.
    #[cfg(unix)]
    #[test]
    fn a_smaller_find_lists_the_links_or_stops_the_upload() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().expect("dir");
        let (there, bin) = (dir.path().join("there"), dir.path().join("bin"));
        for d in [&there, &bin] {
            fs::create_dir_all(d).expect("folder");
        }
        link_dir(dir.path(), &there.join("it's a link"));
        let find = bin.join("find");
        let conn = load("{host: h, user: u}").expect("conn");
        let ops = RemoteOps {
            conn: &conn,
            launch: &Value::Null,
            env: &Env::system(),
        };
        let argv = list_argv(&ops, &platform::os_str_bytes(there.as_os_str())).expect("argv");
        let command = String::from_utf8(argv.last().expect("command").clone()).expect("text");
        let path = format!("{}:{}", bin.display(), std::env::var("PATH").expect("PATH"));
        let run = |refused: &str| {
            let text = format!(
                "#!/bin/sh\nfor a do case $a in {refused}) exit 1;; esac; done\nexec /usr/bin/find \"$@\"\n"
            );
            fs::write(&find, text).expect("find");
            fs::set_permissions(&find, fs::Permissions::from_mode(0o755)).expect("mode");
            let mut sh = Command::new("sh");
            sh.args(["-c", &command]).env("PATH", &path);
            sh.output().expect("run")
        };
        let out = run("+");
        assert_eq!(out.status.code(), Some(0), "{out:?}");
        assert_eq!(out.stdout, b"TG-LINKS\0./it's a link\0TG-LINKS-END\0");
        let out = run("-exec");
        assert_eq!(out.status.code(), Some(3), "{out:?}");
        assert!(String::from_utf8_lossy(&out.stderr).contains("cannot list the links"));
        check(&there, &out.stdout).expect_err("no end mark");
    }

    #[test]
    fn an_answer_that_is_not_whole_stops_the_upload() {
        let here = std::env::temp_dir();
        for out in [
            "",
            "motd\n",
            "TG-LINKS\0",
            "TG-LINKS\0./a\0",
            "TG-LINKS-END\0",
        ] {
            check(&here, out.as_bytes()).expect_err(out);
        }
        assert_eq!(check(&here, b"motd\nTG-LINKS\0TG-LINKS-END\0"), Ok(()));
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_nobody_can_look_into_counts_and_the_home_folder_is_found() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().expect("dir");
        let (local, there) = (dir.path().join("l"), dir.path().join("r"));
        for d in [local.join("shut"), there.join("shut"), there.join("own")] {
            fs::create_dir_all(d).expect("folder");
        }
        let mode = |name: &str, mode| {
            fs::set_permissions(there.join(name), fs::Permissions::from_mode(mode)).expect("mode");
        };
        mode("own", 0o300);
        if fs::read_dir(there.join("own")).is_ok() {
            return; // root reads everything
        }
        let other = check(&local, &on_host(&there));
        mode("shut", 0o300);
        let same = check(&local, &on_host(&there));
        mode("own", 0o700);
        mode("shut", 0o700);
        assert_eq!(other, Ok(()), "nothing is sent there");
        same.expect_err("links in it would stay unseen");
    }
}
