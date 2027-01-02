//! Side commands: free space, names of a folder, `stat` and the terminal user.

use serde_json::Value as J;

use super::resources::RESOURCE_TRIES;
use crate::config::doc::Value;
use crate::remote::listing::{
    Argv, RemoteEntry, RemoteOps, display_name, machine_key, parse_df_output, parse_du_output,
    parse_ls_output,
};
use crate::remote::local_list::{self};
use crate::remote::terminal_user::{TerminalUser, parse_probe};

use super::{
    FilesCtx, FilesEffect, FilesService, LOCAL_IGNORES_CASE, RESOURCES_NO_MASTER, SideStat,
    parse_resource_output,
};

/// The JSON of a folder's names for Commander's collision check: hidden entries included;
/// `ignoreCase`: names differing only by case are one file there.
fn names_json(entries: &[RemoteEntry], ignore_case: bool) -> String {
    let names: Vec<J> = entries
        .iter()
        .filter_map(|e| {
            let name = std::str::from_utf8(&e.name).ok()?;
            Some(serde_json::json!({
                "name": name,
                "isDir": e.is_dir,
                "isLink": e.is_link,
            }))
        })
        .collect();
    serde_json::json!({ "names": names, "ignoreCase": ignore_case }).to_string()
}

/// The failure JSON of [`FilesService::list_names`]: never an empty list.
fn names_error(dir: &[u8]) -> String {
    serde_json::json!({ "error": format!("Cannot list {}", display_name(dir)) }).to_string()
}

impl FilesService {
    /// Asks for the free space of the shown folder (Commander's status line): local `statvfs`
    /// off the window thread or `df -Pk` on the host through a side command. Any older answer
    /// is dropped; no target or folder clears it.
    pub fn refresh_free_space(&mut self, ctx: &FilesCtx<'_>) -> Vec<FilesEffect> {
        self.free_gen += 1;
        let generation = self.free_gen;
        self.free_space = None;
        let mut fx = vec![FilesEffect::SetFreeSpace(None)];
        let cwd = self.panel.cwd().to_vec();
        if !self.panel.has_target() || cwd.is_empty() {
            return fx;
        }
        if self.is_local() {
            fx.push(FilesEffect::LocalFreeSpace {
                generation,
                path: cwd,
            });
            return fx;
        }
        let Some(conn) = self.panel.conn().cloned() else {
            return fx;
        };
        fx.extend(
            self.side_start(ctx, &conn, SideStat::FreeSpace { generation }, |o| {
                o.free_space_argv(&cwd)
            }),
        );
        fx
    }

    /// Lists the immediate names (hidden included) of `dir` for Commander's collision
    /// check: the local folder synchronously ([`FilesEffect::NamesListed`]), a host folder
    /// through a side command (never the panel's command, so `busy` is untouched).
    pub fn list_names(&mut self, ctx: &FilesCtx<'_>, request: u64, dir: &[u8]) -> Vec<FilesEffect> {
        if self.is_local() {
            let json = match local_list::list_dir(dir, &|_| String::new()) {
                Ok(entries) => names_json(&entries, LOCAL_IGNORES_CASE),
                Err(_) => names_error(dir),
            };
            return vec![FilesEffect::NamesListed { request, json }];
        }
        let Some(conn) = self.panel.conn().cloned() else {
            return vec![FilesEffect::NamesListed {
                request,
                json: names_error(dir),
            }];
        };
        self.side_start(
            ctx,
            &conn,
            SideStat::Names {
                request,
                dir: dir.to_vec(),
            },
            |o| o.list_dir_argv(dir),
        )
    }

    /// A local `statvfs` answered (`generation` drops stale answers).
    pub fn free_space_done(&mut self, generation: u64, bytes: Option<u64>) -> Vec<FilesEffect> {
        if generation != self.free_gen {
            return Vec::new();
        }
        self.free_space = bytes;
        vec![FilesEffect::SetFreeSpace(bytes)]
    }

    // ---- side commands --------------------------------------------------------------------

    /// `stat`s `remote` on `conn` in the background (not the panel's command: the edit may
    /// belong to another host); the answer goes to [`Self::side_stat_done`]. Anything that
    /// keeps the stat from running counts as "unknown", which never blocks a save.
    pub fn side_stat(
        &mut self,
        ctx: &FilesCtx<'_>,
        conn: &Value,
        remote: &[u8],
        what: SideStat,
    ) -> Vec<FilesEffect> {
        self.side_start(ctx, conn, what, |o| o.stat_argv(remote))
    }

    /// Lists the host's processes to see who runs the terminal whose folder-tracking start
    /// reported `pid`; the answer lands as [`FilesEffect::UserProbed`].
    pub fn probe_terminal_user(
        &mut self,
        ctx: &FilesCtx<'_>,
        conn: &Value,
        root: u32,
        host: &str,
    ) -> Vec<FilesEffect> {
        self.side_start(
            ctx,
            conn,
            SideStat::UserProbe {
                root,
                host: host.to_owned(),
            },
            |o| o.user_probe_argv(),
        )
    }

    /// Registers a side run and emits its [`FilesEffect::SideRun`]; an argv build failure
    /// answers as a failed stat, exactly like a side command that never ran.
    pub(super) fn side_start(
        &mut self,
        ctx: &FilesCtx<'_>,
        conn: &Value,
        what: SideStat,
        build_argv: impl FnOnce(&RemoteOps<'_>) -> Result<Argv, String>,
    ) -> Vec<FilesEffect> {
        let token = self.take_token();
        self.side_pending.insert(token, what.clone());
        match ctx.build(conn, build_argv) {
            Ok(argv) => vec![FilesEffect::SideRun {
                token,
                conn: conn.clone(),
                argv,
                what,
            }],
            Err(e) => {
                let mut fx = self.side_stat_done(token, 1, &[]);
                if !e.is_empty() {
                    fx.push(FilesEffect::Say(e));
                }
                fx
            }
        }
    }

    /// A side command finished (`rc`, stdout) — the answer the adapter reports for its
    /// [`FilesEffect::SideRun`]: the user probe becomes `terminalUser`, a base stat is
    /// remembered, a save check is uploaded over an unchanged server copy or turned into
    /// an edit conflict question. Unknown tokens (a cancelled run) are ignored.
    pub fn side_stat_done(&mut self, token: u64, rc: i32, out: &[u8]) -> Vec<FilesEffect> {
        let Some(what) = self.side_pending.remove(&token) else {
            return Vec::new();
        };
        let now = Some(String::from_utf8_lossy(out).trim().to_owned())
            .filter(|t| rc == 0 && !t.is_empty());
        match what {
            SideStat::UserProbe { root, host } => self.user_probe_done(root, &host, rc, out),
            SideStat::FreeSpace { generation } => {
                if generation != self.free_gen {
                    return Vec::new();
                }
                let bytes = (rc == 0).then(|| parse_df_output(out)).flatten();
                self.free_space = bytes;
                vec![FilesEffect::SetFreeSpace(bytes)]
            }
            SideStat::DirSize { generation, name } => {
                if generation != self.dir_size_gen {
                    return Vec::new();
                }
                self.dir_size_inflight.remove(&name);
                let Some(bytes) = parse_du_output(out) else {
                    return Vec::new();
                };
                self.dir_sizes.insert(name, bytes);
                vec![FilesEffect::DirSizeChanged]
            }
            SideStat::Names { request, dir } => {
                let json = if rc == 0 {
                    match parse_ls_output(out) {
                        Ok((_, entries)) => names_json(&entries, self.ignores_case()),
                        Err(_) => names_error(&dir),
                    }
                } else {
                    names_error(&dir)
                };
                vec![FilesEffect::NamesListed { request, json }]
            }
            SideStat::Resources { generation } => {
                if generation != self.resources_gen {
                    return Vec::new();
                }
                self.resources_inflight = false;
                // No shared connection (not logged in yet, or closed): nothing to show.
                if rc == RESOURCES_NO_MASTER {
                    return self.no_resource_data();
                }
                let Some(stats) = (rc == 0).then(|| parse_resource_output(out)).flatten() else {
                    // A failed read (cd/df hiccup, race with the session): keep the last good
                    // stats, until it keeps failing.
                    self.resources_failures += 1;
                    if self.resources_failures >= RESOURCE_TRIES {
                        return self.no_resource_data();
                    }
                    return Vec::new();
                };
                self.resources_failures = 0;
                self.resources = Some(stats);
                vec![FilesEffect::SetResources(Some(stats))]
            }
            SideStat::Base(local) => match now {
                Some(n) => {
                    self.edit_base.insert(local, n);
                    Vec::new()
                }
                None => {
                    self.edit_base.remove(&local);
                    Vec::new()
                }
            },
            SideStat::Check(up) => {
                let base = self.edit_base.get(&up.local);
                if base.is_some() && now.is_some() && base != now.as_ref() {
                    let name =
                        display_name(up.remote.rsplit(|b| *b == b'/').next().unwrap_or_default());
                    let question = format!(
                        "{name} changed on the server since you opened it. Upload your save over it?\n\nCancel keeps the server copy; your next save asks again."
                    );
                    let local = up.local.to_string_lossy().into_owned();
                    self.edit_conflicts.insert(up.local.clone(), up);
                    vec![
                        FilesEffect::Say(format!(
                            "Not uploaded yet: {name} changed on the server."
                        )),
                        FilesEffect::EditConflict { question, local },
                    ]
                } else {
                    self.enqueue_save(up)
                }
            }
        }
    }

    /// The answer to a terminal-user probe; one for a host the panel left is dropped.
    fn user_probe_done(&mut self, root: u32, host: &str, rc: i32, out: &[u8]) -> Vec<FilesEffect> {
        if self.panel.conn().map(machine_key).as_deref() != Some(host) {
            return Vec::new();
        }
        let found = (rc == 0)
            .then(|| parse_probe(out, root))
            .flatten()
            .filter(TerminalUser::switched);
        let json = found.map_or_else(String::new, |t| {
            serde_json::json!({
                "user": t.user,
                "login": t.login,
                "pid": t.pid,
                "root": root,
                "snippet": t.takes_snippet(),
            })
            .to_string()
        });
        let mut fx = Vec::new();
        if json.is_empty() {
            fx.push(FilesEffect::SetListingError(String::new())); // back to the login user
        }
        fx.push(FilesEffect::UserProbed { json });
        fx
    }
}
