//! `termigator_core::remote::transfers` golden corpus
//! (compat/golden/transfers_*.json) and the queue logic tests.

mod common;

use std::path::PathBuf;

use serde_json::Value as J;
use termigator_core::proc::transfer::Event;
use termigator_core::remote::transfers::{
    Applied, CLOSING_TEXT, CancelStep, JobState, Progress, RelayPlan, StopRunning, TransferJob,
    TransferQueue, close_question, host_target, job_json, parse_progress, resumable, resumed,
    retried, split_updates, state_text, stop_of_running, title_text, ungated_argv,
};

fn job() -> TransferJob {
    TransferJob::new(
        true,
        PathBuf::from("/l"),
        b"/r".to_vec(),
        b"x".to_vec(),
        vec![b"true".to_vec()],
        vec![(
            "SSHPASS".to_owned(),
            termigator_core::vault::Secret::new(b"hunter2".to_vec()),
        )],
    )
}

#[test]
fn parse_matches_golden() {
    let cases = common::golden("transfers_parse");
    assert!(cases.len() >= 25);
    for case in &cases {
        let n = common::name(case);
        let got = parse_progress(case["input"].as_str().expect("input"));
        let want = match &case["expect"] {
            J::Null => None,
            e => Some(Progress {
                percent: e["percent"].as_u64().expect("percent") as u8,
                size: e["size"].as_str().expect("size").to_owned(),
                rate: e["rate"].as_str().expect("rate").to_owned(),
                eta: e["eta"].as_str().expect("eta").to_owned(),
            }),
        };
        assert_eq!(got, want, "{n}");
    }
}

#[test]
fn split_keeps_only_the_newest_complete_characters_of_a_long_tail() {
    let (_, mut tail) = split_updates("", &"€".repeat(3000));
    for _ in 0..4 {
        let (lines, rest) = split_updates(&tail, "😀");
        assert!(lines.is_empty());
        tail = rest;
    }
    assert!(tail.len() <= 4096, "unbounded tail: {} bytes", tail.len());
    assert!(tail.len() > 4092 && tail.ends_with("😀😀😀😀"));
    let (lines, rest) = split_updates(&tail, "\rnext\n");
    assert_eq!(lines, [tail, "next".to_owned()]);
    assert!(rest.is_empty());
}
#[test]
fn split_matches_golden() {
    let cases = common::golden("transfers_split");
    assert!(cases.len() >= 40);
    for case in &cases {
        let n = common::name(case);
        let mut pending = String::new();
        let steps = case["steps"].as_array().expect("steps");
        let want = case["expect"].as_array().expect("expect");
        assert_eq!(steps.len(), want.len(), "{n}");
        for (i, (chunk, w)) in steps.iter().zip(want).enumerate() {
            let (lines, tail) = split_updates(&pending, chunk.as_str().expect("chunk"));
            let want_lines: Vec<&str> = w["lines"]
                .as_array()
                .expect("lines")
                .iter()
                .filter_map(J::as_str)
                .collect();
            assert_eq!(lines, want_lines, "{n} step {i}");
            assert_eq!(tail, w["tail"].as_str().expect("tail"), "{n} step {i}");
            pending = tail;
        }
    }
}

#[test]
fn queue_matches_golden() {
    let cases = common::golden("transfers_queue");
    assert!(cases.len() >= 60);
    for case in &cases {
        let n = common::name(case);
        let parallel = case["parallel"].as_i64().expect("parallel");
        let mut q = TransferQueue::new(usize::try_from(parallel).unwrap_or(0));
        let mut ids: Vec<u64> = Vec::new();
        let num = |ids: &[u64], v: &[u64]| -> Vec<u64> {
            v.iter()
                .map(|id| ids.iter().position(|x| x == id).expect("known id") as u64)
                .collect()
        };
        let list = |v: &J| -> Vec<u64> {
            v.as_array()
                .expect("list")
                .iter()
                .map(|x| x.as_u64().expect("index"))
                .collect()
        };
        for (i, (op, want)) in case["ops"]
            .as_array()
            .expect("ops")
            .iter()
            .zip(case["expect"].as_array().expect("expect"))
            .enumerate()
        {
            let at = format!("{n} op {i}");
            match op[0].as_str().expect("op") {
                "add" => ids.push(q.add(job())),
                "set" => {
                    let id = ids[op[1].as_u64().expect("job") as usize];
                    let st = JobState::parse(op[2].as_str().expect("state")).expect("state");
                    // a cleared (detached) job is ignored
                    if let Some(j) = q.get_mut(id) {
                        j.state = st;
                    }
                }
                "startable" => assert_eq!(num(&ids, &q.startable()), list(want), "{at}"),
                "running" => assert_eq!(num(&ids, &q.running()), list(want), "{at}"),
                "clear" => {
                    let gone: Vec<u64> = q.clear_finished().iter().map(|j| j.id).collect();
                    assert_eq!(num(&ids, &gone), list(want), "{at}");
                }
                "active" => assert_eq!(q.active(), want.as_bool().expect("bool"), "{at}"),
                other => panic!("{at}: unknown op {other}"),
            }
        }
    }
}

#[test]
fn real_openssh_meter_lines() {
    let p = parse_progress(
        "big.bin                                         0%    0     0.0KB/s   --:-- ETA",
    )
    .expect("meter");
    assert_eq!(
        (p.percent, p.size.as_str(), p.rate.as_str(), p.eta.as_str()),
        (0, "0", "0.0KB/s", "--:--")
    );
    let p = parse_progress(
        "big.bin                                       100%  381MB -2097151.-9KB/s   00:00",
    )
    .expect("meter");
    assert_eq!(
        (p.percent, p.size.as_str(), p.rate.as_str()),
        (100, "381MB", "")
    );
    assert_eq!(parse_progress("scp: /x: No such file or directory"), None);
}

#[test]
fn queue_runs_at_most_parallel_in_fifo_order() {
    let mut q = TransferQueue::new(2);
    let ids: Vec<u64> = (0..4).map(|_| q.add(job())).collect();
    assert_eq!(q.startable(), ids[..2]);
    q.get_mut(ids[0]).expect("job").state = JobState::Running;
    assert_eq!(q.startable(), ids[1..2]);
    q.get_mut(ids[1]).expect("job").state = JobState::Running;
    assert!(q.startable().is_empty());
    q.get_mut(ids[0]).expect("job").state = JobState::Done;
    assert_eq!(q.startable(), ids[2..3]);
}

#[test]
fn clear_finished_keeps_active() {
    let mut q = TransferQueue::default();
    let (a, b, c) = (q.add(job()), q.add(job()), q.add(job()));
    q.get_mut(a).expect("job").state = JobState::Done;
    q.get_mut(b).expect("job").state = JobState::Cancelled;
    let gone: Vec<u64> = q.clear_finished().iter().map(|j| j.id).collect();
    assert_eq!(gone, [a, b]);
    assert_eq!(q.jobs().len(), 1);
    assert_eq!(q.jobs()[0].id, c);
    assert!(q.active());
}

#[test]
fn debug_hides_the_password_env() {
    let text = format!("{:?}", job());
    assert!(
        !text.contains("hunter2") && !text.contains("SSHPASS"),
        "{text}"
    );
}

/// The state column: queued, starting, the meter text (with and without an
/// eta) and the failure reason.
#[test]
fn state_texts_follow_golden() {
    let mut j = job();
    assert_eq!(state_text(&j), "queued");
    j.state = JobState::Running;
    assert_eq!(state_text(&j), "starting…");
    j.progress = Some(Progress {
        percent: 40,
        size: "171MB".into(),
        rate: "12MB/s".into(),
        eta: "00:05".into(),
    });
    assert_eq!(state_text(&j), "171MB · 00:05");
    if let Some(p) = j.progress.as_mut() {
        p.eta = "--:--".into();
    }
    assert_eq!(state_text(&j), "171MB");
    j.progress = Some(Progress {
        percent: 40,
        size: "171MB".into(),
        rate: "12MB/s".into(),
        eta: String::new(),
    });
    assert_eq!(state_text(&j), "171MB");
    j.state = JobState::Failed;
    j.error = "Permission denied".into();
    assert_eq!(state_text(&j), "failed: Permission denied");
}

/// The JSON QML shows: the arrow label, the tooltip, the percent and the
/// speed hidden once the job is finished.
#[test]
fn job_json_has_label_arrow_and_hides_speed_once_finished() {
    let mut j = job();
    j.id = 7;
    j.state = JobState::Running;
    j.progress = Some(Progress {
        percent: 40,
        size: "1MB".into(),
        rate: "2MB/s".into(),
        eta: "00:01".into(),
    });
    let v: J = serde_json::from_str(&job_json(&j, "edit:1", "left")).unwrap_or_default();
    assert_eq!(v["label"], "↑ x");
    assert_eq!(v["tooltip"], "/l  →  /r");
    assert_eq!(v["percent"], 40);
    assert_eq!(v["speed"], "2MB/s");
    assert_eq!(v["purpose"], "edit:1");
    assert_eq!(v["owner"], "left");
    j.state = JobState::Done;
    let v: J = serde_json::from_str(&job_json(&j, "", "")).unwrap_or_default();
    assert_eq!(v["percent"], 100);
    assert_eq!(v["speed"], "");
}

/// The tab title counts the active jobs.
#[test]
fn title_counts_active_jobs() {
    assert_eq!(title_text(0), "Transfers");
    assert_eq!(title_text(3), "Transfers — 3 active");
}

/// The G4 rewrite of a transfer's byte argv: both spellings of
/// `ControlMaster=auto` become `no`, nothing else changes.
#[test]
fn ungated_argv_rewrites_the_control_master() {
    let argv = vec![
        b"sshpass".to_vec(),
        b"-e".to_vec(),
        b"scp".to_vec(),
        b"-oControlMaster=auto".to_vec(),
        b"ControlMaster=auto".to_vec(),
        b"-oControlPath=/run/user/1/cm-%C".to_vec(),
        b"u@h.invalid:/r/f".to_vec(),
    ];
    assert_eq!(
        ungated_argv(&argv),
        vec![
            b"sshpass".to_vec(),
            b"-e".to_vec(),
            b"scp".to_vec(),
            b"-oControlMaster=no".to_vec(),
            b"ControlMaster=no".to_vec(),
            b"-oControlPath=/run/user/1/cm-%C".to_vec(),
            b"u@h.invalid:/r/f".to_vec(),
        ]
    );
}

/// The stopping rule for a running job: parked at the gate → the attempt is
/// withdrawn; started → the usual handle cancel.
#[test]
fn stop_of_running_follows_the_park() {
    assert_eq!(stop_of_running(true), StopRunning::Withdraw);
    assert_eq!(stop_of_running(false), StopRunning::CancelHandle);
}

fn progress() -> Event {
    Event::Progress {
        percent: 40,
        size: "171MB".to_owned(),
        speed: "12.3MB/s".to_owned(),
        eta: "00:05".to_owned(),
    }
}

/// A Progress event on a running job replaces its progress (the speed is the
/// meter's rate); a finished job and an unknown id ignore it.
#[test]
fn apply_progresses_a_running_job_only() {
    let mut q = TransferQueue::default();
    let id = q.add(job());
    // A queued job is unfinished: progress is accepted there too (the caller
    // only ignores it for finished or unknown jobs).
    assert_eq!(q.apply(id, &progress()), Applied::Updated);
    q.take_to_start(id).expect("queued");
    assert_eq!(q.apply(id, &progress()), Applied::Updated);
    let j = q.get(id).expect("job");
    let p = j.progress.as_ref().expect("progress");
    assert_eq!(
        (p.percent, p.size.as_str(), p.rate.as_str(), p.eta.as_str()),
        (40, "171MB", "12.3MB/s", "00:05")
    );
    assert_eq!(j.state, JobState::Running);
    assert_eq!(q.apply(u64::MAX, &progress()), Applied::Ignored);
    q.apply(id, &Event::Done);
    assert_eq!(q.apply(id, &progress()), Applied::Ignored, "finished now");
    let p = q.get(id).expect("job").progress.as_ref().expect("kept");
    assert_eq!(p.percent, 40, "the finished job keeps its last progress");
}

/// A final event sets the final state; a job the user cancelled stays
/// cancelled whatever the process did last.
#[test]
fn a_user_cancel_wins_over_a_done_event() {
    let mut q = TransferQueue::default();
    let id = q.add(job());
    q.take_to_start(id).expect("queued");
    q.cancel(&[id], |_| false);
    assert_eq!(q.get(id).expect("job").state, JobState::Cancelled);
    assert_eq!(q.apply(id, &Event::Done), Applied::Finished);
    let j = q.get(id).expect("job");
    assert_eq!(j.state, JobState::Cancelled);
    assert_eq!(j.error, "", "a Done event says nothing");
}

/// A Failed event stores its message as the job's error.
#[test]
fn a_failed_event_keeps_its_message() {
    let mut q = TransferQueue::default();
    let id = q.add(job());
    q.take_to_start(id).expect("queued");
    let message = "scp: /r/x: Permission denied".to_owned();
    assert_eq!(q.apply(id, &Event::Failed { message }), Applied::Finished);
    let j = q.get(id).expect("job");
    assert_eq!(j.state, JobState::Failed);
    assert_eq!(j.error, "scp: /r/x: Permission denied");
    // Only a user-cancel is sticky: a second final event overwrites again,
    // exactly as the adapter used to.
    assert_eq!(q.apply(id, &Event::Done), Applied::Finished);
    assert_eq!(q.get(id).expect("job").state, JobState::Done);
}

/// An unknown id reports nothing for a final event either.
#[test]
fn apply_of_an_unknown_id_is_ignored() {
    let mut q = TransferQueue::default();
    assert_eq!(q.apply(9, &Event::Done), Applied::Ignored);
    assert_eq!(
        q.apply(
            9,
            &Event::Failed {
                message: "x".into()
            }
        ),
        Applied::Ignored
    );
    assert_eq!(q.apply(9, &Event::Cancelled), Applied::Ignored);
}

/// The cancel of each state: queued is reported, a running job is stopped
/// through its handle — withdrawn instead when its start is parked at the
/// gate — and a finished job is left alone.
#[test]
fn cancel_walks_the_states() {
    let mut q = TransferQueue::new(4);
    let queued = q.add(job());
    let parked = q.add(job());
    let started = q.add(job());
    let done = q.add(job());
    q.take_to_start(parked).expect("queued");
    q.take_to_start(started).expect("queued");
    q.take_to_start(done).expect("queued");
    q.apply(done, &Event::Done);
    let is_parked = |id: u64| id == parked;
    assert_eq!(
        q.cancel(&[queued], is_parked),
        [(queued, CancelStep::Report)]
    );
    assert_eq!(q.get(queued).expect("job").state, JobState::Cancelled);
    assert_eq!(
        q.cancel(&[parked], is_parked),
        [(parked, CancelStep::Withdraw)]
    );
    assert_eq!(q.get(parked).expect("job").state, JobState::Cancelled);
    assert_eq!(
        q.cancel(&[started], is_parked),
        [(started, CancelStep::Stop)]
    );
    assert_eq!(q.get(started).expect("job").state, JobState::Cancelled);
    assert!(q.cancel(&[done], is_parked).is_empty(), "finished stays");
    assert_eq!(q.get(done).expect("job").state, JobState::Done);
    assert!(q.cancel(&[99], is_parked).is_empty(), "unknown id stays");
    // A second cancel of a job already cancelled: no step, no state change.
    assert!(q.cancel(&[queued], is_parked).is_empty());
    assert_eq!(q.get(queued).expect("job").state, JobState::Cancelled);
}

/// Empty `ids` means every job, in the list order.
#[test]
fn empty_ids_cancel_every_job() {
    let mut q = TransferQueue::new(4);
    let a = q.add(job());
    let b = q.add(job());
    let c = q.add(job());
    q.take_to_start(b).expect("queued");
    q.take_to_start(c).expect("queued");
    q.apply(c, &Event::Done);
    assert_eq!(
        q.cancel(&[], |_| false),
        [(a, CancelStep::Report), (b, CancelStep::Stop)]
    );
    assert_eq!(q.get(a).expect("job").state, JobState::Cancelled);
    assert_eq!(q.get(b).expect("job").state, JobState::Cancelled);
}

/// Closing: every unfinished job is cancelled and either withdrawn (a start
/// parked at the gate) or stopped through its handle — a queued job too (it
/// never had a handle and is not reported finished here).
#[test]
fn shutdown_steps_follow_the_park() {
    let mut q = TransferQueue::new(4);
    let queued = q.add(job());
    let started = q.add(job());
    let parked = q.add(job());
    let done = q.add(job());
    q.take_to_start(started).expect("queued");
    q.take_to_start(parked).expect("queued");
    q.take_to_start(done).expect("queued");
    q.apply(done, &Event::Done);
    let is_parked = |id: u64| id == parked;
    assert_eq!(
        q.shutdown(is_parked),
        [
            (queued, CancelStep::Stop),
            (started, CancelStep::Stop),
            (parked, CancelStep::Withdraw),
        ]
    );
    for id in [queued, started, parked] {
        assert_eq!(q.get(id).expect("job").state, JobState::Cancelled, "{id}");
    }
    assert_eq!(
        q.get(done).expect("job").state,
        JobState::Done,
        "finished stays"
    );
    assert!(q.shutdown(is_parked).is_empty(), "nothing unfinished left");
}

/// A job that will not start fails with the closing text.
#[test]
fn fail_closing_fails_with_the_closing_text() {
    let mut q = TransferQueue::default();
    let id = q.add(job());
    q.fail_closing(id);
    let j = q.get(id).expect("job");
    assert_eq!(j.state, JobState::Failed);
    assert_eq!(j.error, CLOSING_TEXT);
    assert_eq!(CLOSING_TEXT, "The application is closing.");
}

/// Only a queued job is claimed for a start, and it comes out Running.
#[test]
fn take_to_start_claims_a_queued_job() {
    let mut q = TransferQueue::default();
    let id = q.add(job());
    let started = q.take_to_start(id).expect("queued");
    assert_eq!(started.id, id);
    assert_eq!(started.state, JobState::Running);
    assert_eq!(started.argv, job().argv, "the data to spawn");
    assert_eq!(q.get(id).expect("job").state, JobState::Running);
    assert!(q.take_to_start(id).is_none(), "not queued any more");
    assert!(q.take_to_start(99).is_none(), "unknown id");
}

/// The resume / retry sources: only failed and cancelled jobs, and the new
/// job a resume / retry builds from one.
#[test]
fn interrupted_resumed_and_retried() {
    let mut q = TransferQueue::default();
    let id = q.add(job());
    assert!(q.interrupted(id).is_none(), "queued is not interrupted");
    q.take_to_start(id).expect("queued");
    assert!(q.interrupted(id).is_none(), "running is not interrupted");
    q.apply(id, &Event::Done);
    assert!(q.interrupted(id).is_none(), "done is not interrupted");
    q.apply(
        id,
        &Event::Failed {
            message: "boom".into(),
        },
    );
    let old = q.interrupted(id).expect("failed").clone();
    assert_eq!(old.id, id);

    let again = resumed(&old);
    assert!(!again.upload, "a resume is a download again");
    assert_eq!(again.label, b"x (resume)".to_vec());
    assert_eq!(
        retried(&again).argv,
        old.argv,
        "Retry runs the original command"
    );
    assert_eq!(again.env, old.env, "the same environment");
    assert_eq!(again.local, old.local);
    assert_eq!(again.remote, old.remote);
    assert_eq!(again.state, JobState::Queued);

    let again = retried(&old);
    assert!(again.upload);
    assert_eq!(again.label, old.label, "the same label");
    assert_eq!(again.argv, old.argv, "the same command");
    assert_eq!(again.env, old.env);
    assert_eq!(again.local, old.local);
    assert_eq!(again.remote, old.remote);
    assert_eq!(again.state, JobState::Queued);
}

/// A relay job reports `relay: true`, cannot be resumed, and its retry stays a relay as a
/// COPY (the move source is gone) in the same folder, which the ended job removed.
#[test]
fn relay_jobs_retry_as_a_copy_and_never_resume() {
    let old_dir = PathBuf::from("/cache/termigator/relay/old");
    let local = old_dir.join("x.txt");
    let local_b = termigator_core::platform::os_str_bytes(local.as_os_str()).into_owned();
    let mut job = TransferJob::new(
        false,
        local.clone(),
        b"/a/x.txt".to_vec(),
        b"x.txt: A \xe2\x86\x92 B".to_vec(),
        vec![local_b.clone(), b"A:/a/x.txt".to_vec()],
        Vec::new(),
    );
    job.moving = Some(termigator_core::remote::host_move::MoveSource::Remote {
        check: Ok(vec![b"check".to_vec()]),
        delete: vec![b"delete".to_vec()],
        path: b"/a/x.txt".to_vec(),
        local: local.clone(),
    });
    let mut upload = TransferJob::new(
        true,
        local,
        b"/b/".to_vec(),
        b"upload".to_vec(),
        vec![local_b, b"B:/b/".to_vec()],
        Vec::new(),
    );
    upload.moving = Some(termigator_core::remote::host_move::MoveSource::Local(
        PathBuf::from("/never"),
    ));
    job.relay = Some(Box::new(RelayPlan {
        upload,
        dir: old_dir.clone(),
    }));
    let json: J = serde_json::from_str(&job_json(&job, "", "left")).expect("json");
    assert_eq!(json["relay"], true);
    assert_eq!(json["moving"], true);
    assert!(!resumable(&job), "a relay has no resume");
    assert!(!resumable(&job_without_relay()), "it never started");

    let again = retried(&job);
    assert!(again.moving.is_none(), "a retry does not move (rule 5)");
    let plan = again.relay.as_ref().expect("still a relay");
    assert_eq!(plan.dir, old_dir);
    assert!(plan.upload.moving.is_none(), "the upload leg is a copy too");
    assert_eq!(again.argv, job.argv);
    assert_eq!(
        plan.upload.argv,
        job.relay.as_ref().expect("relay").upload.argv
    );
    assert_eq!(again.state, JobState::Queued);
}

/// Resume continues only the part this transfer wrote itself: a file or folder that was there
/// before the job (the user said Overwrite) would be taken for that part and corrupted.
#[test]
fn only_a_download_to_a_new_place_is_resumable() {
    let dir = std::env::temp_dir().join(format!("tg-resumable-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("dir");
    std::fs::write(dir.join("old.bin"), "old").expect("old");
    let start = |local: PathBuf, remote: &[u8]| {
        let mut q = TransferQueue::default();
        let mut j = job_without_relay();
        (j.local, j.remote, j.state) = (local, remote.to_vec(), JobState::Queued);
        let id = q.add(j);
        q.take_to_start(id).expect("queued");
        q.apply(id, &Event::Cancelled);
        q.interrupted(id).expect("cancelled").clone()
    };
    for (local, remote) in [
        (dir.join("old.bin"), &b"/r/old.bin"[..]),
        (dir.clone(), b"/r/old.bin"),
    ] {
        let old = start(local, remote);
        assert!(!resumable(&old), "{old:?}");
        let again = retried(&old);
        assert!(!again.upload && again.argv == old.argv, "still a download");
    }
    let new = start(dir.clone(), b"/r/new.bin");
    assert!(resumable(&new));
    assert_eq!(resumed(&new).local, dir.join("new.bin"));
    let unix = termigator_core::config::doc::Value::Null;
    let windows = termigator_core::remote::listing::marked_windows(&unix);
    for (conn, recursive) in [(&unix, true), (&windows, false)] {
        let mut disabled = new.clone();
        disabled.limit_scp_resume(conn, recursive);
        assert!(
            !resumable(&disabled),
            "Folders and Windows downloads only offer Retry"
        );
        let mut queue = TransferQueue::default();
        let id = queue.add(retried(&disabled));
        let running = queue.take_to_start(id).expect("retry starts");
        assert!(!resumable(&running));
    }
    std::fs::write(dir.join("new.bin"), "part").expect("part");
    let mut q = TransferQueue::default();
    let id = q.add(resumed(&new));
    q.take_to_start(id).expect("queued");
    q.apply(id, &Event::Cancelled);
    assert!(
        resumable(q.interrupted(id).expect("cancelled")),
        "again after a second interruption"
    );
    let failed = || Event::Failed {
        message: "x".into(),
    };
    let run = |job: TransferJob, events: &[Event]| {
        let mut q = TransferQueue::default();
        let id = q.add(job);
        q.take_to_start(id).expect("queued");
        for ev in events {
            q.apply(id, ev);
        }
        q.interrupted(id).expect("failed").clone()
    };
    assert!(
        resumable(&run(resumed(&new), &[Event::PartKept, failed()])),
        "the connection was lost again"
    );
    let refused = run(resumed(&new), &[failed()]);
    assert!(!resumable(&refused), "the part does not fit: only Retry");
    assert!(
        resumable(&run(retried(&refused), &[failed()])),
        "the download that started over can be resumed"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// Two saves of one file from an editor are both wanted, but never at the same time: the older one
/// could end last and leave its text on the server. Other jobs do not wait for them.
#[test]
fn saves_of_one_file_go_one_after_another() {
    let conn = termigator_core::config::doc::load("{host: h, user: u}").expect("yaml");
    let to = |path: &[u8]| {
        let mut j = job();
        j.writes = vec![host_target(&conn, path)];
        j
    };
    let mut q = TransferQueue::new(2);
    let older = q.add(to(b"/d/x"));
    let newer = q.add(to(b"/d/x"));
    let newest = q.add(to(b"/d/x"));
    let other = q.add(to(b"/d/y"));
    assert_eq!(q.startable(), [older, other]);
    q.take_to_start(older).expect("queued");
    assert_eq!(q.startable(), [other], "the first save still runs");
    q.take_to_start(other).expect("queued");
    q.apply(other, &Event::Done);
    assert!(q.startable().is_empty());
    q.apply(older, &Event::Done);
    assert_eq!(q.startable(), [newer]);
    q.take_to_start(newer).expect("queued");
    q.apply(newer, &Event::Done);
    assert_eq!(q.startable(), [newest]);
}

/// Two unfinished transfers never write to one place: the second is refused before it starts,
/// and may be retried once the first has ended.
#[test]
fn a_second_job_with_the_same_target_is_refused() {
    let conn = |os: &str| {
        termigator_core::config::doc::load(&format!("{{host: h, user: u, remote_os: {os}}}"))
            .expect("yaml")
    };
    let to = |conn: &termigator_core::config::doc::Value, path: &[u8]| {
        let mut j = job();
        j.writes = vec![host_target(conn, path)];
        j
    };
    let (linux, windows) = (conn("linux"), conn("windows"));
    let mut q = TransferQueue::default();
    let first = q.add(to(&linux, b"/d/x"));
    assert!(!q.refuse_taken(first), "alone");
    let other = q.add(to(&linux, b"/d/X"));
    assert!(!q.refuse_taken(other), "another file where case counts");
    let second = q.add(to(&linux, b"/d/x/"));
    assert!(q.refuse_taken(second));
    let refused = q.interrupted(second).expect("failed").clone();
    assert!(refused.error.starts_with("Not started"), "{refused:?}");
    q.apply(first, &Event::Done);
    let again = q.add(retried(&refused));
    assert!(!q.refuse_taken(again), "the first has ended");

    let a = q.add(to(&windows, b"/C:/d/x"));
    let b = q.add(to(&windows, b"/C:/d/X"));
    assert!(!q.refuse_taken(a) && q.refuse_taken(b), "one file there");
}

fn job_without_relay() -> TransferJob {
    let mut j = TransferJob::new(
        false,
        PathBuf::from("/l"),
        b"/r".to_vec(),
        b"x".to_vec(),
        vec![b"true".to_vec()],
        Vec::new(),
    );
    j.state = JobState::Failed;
    j
}

/// The counters and the close question.
#[test]
fn counts_and_the_close_question() {
    let mut q = TransferQueue::new(2);
    let a = q.add(job());
    let b = q.add(job());
    assert_eq!(q.counts(), (2, 2));
    q.take_to_start(a).expect("queued");
    q.apply(b, &Event::Done);
    assert_eq!(q.counts(), (1, 2));
    assert_eq!(close_question(0), "");
    assert_eq!(
        close_question(1),
        "1 file transfer(s) are still in progress in this tab. Stop them and close it?"
    );
}

#[test]
fn same_host_jobs_keep_the_operation_and_reserve_every_target_until_exit() {
    use termigator_core::config::doc::{self, Value};
    use termigator_core::proto::ssh::Env;
    use termigator_core::remote::listing::RemoteOps;
    use termigator_core::remote::transfers::{HostOperation, TAKEN_TEXT};
    let conn = doc::load("{host: box, user: test}").expect("connection");
    let ops = RemoteOps {
        conn: &conn,
        launch: &Value::Null,
        env: &Env::system(),
    };
    let make = |op, sources: &[&[u8]], target: &[u8]| {
        TransferJob::on_host(
            &ops,
            op,
            sources.iter().map(|s| s.to_vec()).collect(),
            target.to_vec(),
            Vec::new(),
        )
        .expect("job")
    };
    let mut q = TransferQueue::new(1);
    let id = q.add(make(
        HostOperation::Move,
        &[b"/src/a", b"/src/b"],
        b"/target/",
    ));
    let running = q.take_to_start(id).expect("start");
    assert!(!resumable(&running));
    let json: J = serde_json::from_str(&job_json(&running, "", "right")).expect("json");
    assert_eq!(json["onHost"], "move");
    assert_eq!(json["onHostKey"], "test@box:22");
    assert_eq!(json["label"], "→ 2 items");
    assert_eq!(json["tooltip"], "/src  →  /target/");
    assert_eq!(json["owner"], "right");
    assert_eq!(json["resumable"], false);
    assert_eq!(json["stateText"], "running");

    let different = q.add(make(HostOperation::Copy, &[b"/src/x"], b"/target"));
    assert!(!q.refuse_taken(different));
    assert!(q.startable().is_empty());
    assert_eq!(q.cancel(&[id], |_| false), [(id, CancelStep::Stop)]);
    let copy_as = make(HostOperation::CopyAs, &[b"/src/x"], b"/target/b");
    let duplicate = q.add(copy_as);
    assert!(q.refuse_taken(duplicate));
    assert_eq!(q.get(duplicate).expect("failed").error, TAKEN_TEXT);
    assert!(q.startable().is_empty());
    assert_eq!(
        q.apply(
            id,
            &Event::Note {
                message: "The host may still be finishing.".to_owned()
            }
        ),
        Applied::Updated
    );
    q.apply(id, &Event::Cancelled);
    assert_eq!(q.startable(), [different]);

    for (old, operation, label) in [
        (id, HostOperation::Move, "move"),
        (different, HostOperation::Copy, "copy"),
        (duplicate, HostOperation::CopyAs, "copy"),
    ] {
        let old = q.get(old).expect("old job");
        let again = retried(old);
        assert_eq!(again.writes, old.writes);
        assert_eq!(again.on_host.as_ref().expect("again").operation, operation);
        let json: J = serde_json::from_str(&job_json(&again, "", "")).expect("json");
        assert_eq!(json["onHost"], label);
    }
}

/// A job on this computer runs through the same queue: progress, the end, Retry.
#[test]
fn a_job_on_this_computer_goes_through_the_queue() {
    use termigator_core::proc::transfer::start_in_process;
    use termigator_core::remote::local_copy::{self, Existing, Operation};

    let dir = std::env::temp_dir().join(format!("tg-queue-local-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("to")).expect("dirs");
    std::fs::write(dir.join("a.txt"), "aaa").expect("a");
    std::fs::write(dir.join("b.txt"), "bbb").expect("b");
    let copy = local_copy::Job {
        operation: Operation::Move,
        sources: vec![dir.join("a.txt"), dir.join("b.txt")],
        target: dir.join("to"),
        rename: None,
        existing: Existing::Refuse,
        asked: std::time::SystemTime::now(),
    };
    let mut q = TransferQueue::new(1);
    let id = q.add(TransferJob::on_computer(copy));
    let started = q.take_to_start(id).expect("queued");
    let json: J = serde_json::from_str(&job_json(&started, "", "")).expect("json");
    assert_eq!(json["label"], "→ 2 items");
    assert_eq!(json["onComputer"], "move");
    let copy = started.on_computer.expect("local");
    let handle =
        start_in_process(move |cancelled, report| local_copy::transfer(&copy, cancelled, report));
    let mut progress = 0;
    while let Ok(ev) = handle
        .events()
        .recv_timeout(std::time::Duration::from_secs(20))
    {
        progress += usize::from(matches!(ev, Event::Progress { .. }));
        if q.apply(id, &ev) == Applied::Finished {
            break;
        }
    }
    assert_eq!(q.get(id).expect("job").state, JobState::Done);
    assert!(progress > 0);
    assert!(dir.join("to/b.txt").is_file() && !dir.join("b.txt").exists());

    // Retry of an interrupted move takes what is still there.
    std::fs::write(dir.join("b.txt"), "again").expect("b");
    let again = retried(q.get(id).expect("job")).on_computer.expect("local");
    assert_eq!(again.sources, [dir.join("b.txt")]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Retry checks the links on the host again.
#[test]
fn a_retried_upload_keeps_its_link_check() {
    let mut upload = job();
    upload.links = Some(vec![b"list".to_vec()]);
    assert_eq!(retried(&upload).links, upload.links);
    let mut relayed = job();
    relayed.relay = Some(Box::new(RelayPlan {
        upload: upload.clone(),
        dir: "/tmp/x".into(),
    }));
    let again = retried(&relayed).relay.expect("still a relay");
    assert_eq!(again.upload.links, upload.links);
}
