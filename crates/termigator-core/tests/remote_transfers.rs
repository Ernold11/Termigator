//! `termigator_core::remote::transfers` golden corpus
//! (compat/golden/transfers_*.json) and the queue logic tests.

mod common;

use std::path::PathBuf;

use serde_json::Value as J;
use termigator_core::proc::transfer::Event;
use termigator_core::remote::transfers::{
    Applied, CLOSING_TEXT, CancelStep, JobState, Progress, StopRunning, TransferJob, TransferQueue,
    close_question, job_json, parse_progress, resumed, retried, split_updates, state_text,
    stop_of_running, title_text, ungated_argv,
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
    let v: J = serde_json::from_str(&job_json(&j, "edit:1")).unwrap_or_default();
    assert_eq!(v["label"], "↑ x");
    assert_eq!(v["tooltip"], "/l  →  /r");
    assert_eq!(v["percent"], 40);
    assert_eq!(v["speed"], "2MB/s");
    assert_eq!(v["purpose"], "edit:1");
    j.state = JobState::Done;
    let v: J = serde_json::from_str(&job_json(&j, "")).unwrap_or_default();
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
    assert!(again.argv.is_empty(), "the worker builds the sftp command");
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
