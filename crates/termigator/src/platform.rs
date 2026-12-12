//! How the GUI gets its terminal I/O (ADR-3).
//!
//! One mode on every platform (**feed**): a thread here reads the pty and feeds the session
//! ([`termigator_term_bridge::feed_ghostty_pty`]), the bridge hands input back through
//! `PtyEvents::write` ([`write`] queues it, never blocks the GUI thread) and resizes from the
//! GUI thread. ConPTY has no descriptor to poll; on Unix the reader thread beat the
//! notifier's latency by nothing the app could feel (docs/BENCHMARKS.md §8) and one path is
//! the only path to keep tested.
//!
//! The writer of a session is kept in a registry keyed by `(sessionId, epoch)` (plan §2, W3),
//! so `on_write` can find the writer of exactly the generation that produced the bytes: a
//! reentrant attach creates a writer under the *new* epoch, and the old bytes can never be
//! delivered to it. That writer is what keeps the reader alive on Windows: ConPTY does not
//! close the output pipe when the child exits, so [`detach`] (tab closed or child reaped)
//! drops the sender, the writer thread closes its half and only then does the reader see EOF.
//!
//! # Input policy
//!
//! The GUI thread never blocks and the buffer never grows without end. Each session's input
//! is a bounded [`InputLane`] behind `PtyEvents::write` ([`write`]): `try_send` only, so a
//! session whose program stopped reading (while its output keeps asking for replies) cannot
//! grow the queue. A lane is bounded by chunks ([`WRITE_QUEUE`]) *and* by bytes accepted but
//! not yet written ([`MAX_QUEUED_BYTES`], because a chunk can be a whole paste). Past either
//! limit the chunk is **dropped** and reported ([`Pushed::Rejected`]); the caller warns once
//! per overload episode. Once a chunk is dropped the lane takes nothing more until the writer
//! has drained everything accepted (`queued == 0`), so the dropped input is one contiguous run
//! and never interleaves with accepted chunks (a keystroke slipping in between the pieces of a
//! dropped burst would garble what the program reads). Close and
//! EOF are *not* queue items and can never be starved by a full lane: `detach` drops the
//! lane's sender (the writer thread ends and closes its half), and EOF comes from the reader
//! thread. Focus reports are input bytes and follow the same policy as keys.

use std::{
    collections::HashMap,
    io,
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
    sync::mpsc,
    sync::{Arc, Mutex, OnceLock},
    thread,
};

use termigator_core::proc::pty::Pty;

use crate::app::sessions::SessionHandle;

/// Writers keyed by `(id, epoch)`: the sender of exactly one session incarnation.
type WriterMap = HashMap<(u64, u64), InputLane>;
type Writers = Mutex<WriterMap>;

fn writers() -> &'static Writers {
    static WRITERS: OnceLock<Writers> = OnceLock::new();
    WRITERS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// A poisoned registry is still a usable map (a panic in a thread must not lose the writer of
/// another session), so the guard is recovered instead of unwrapped.
fn lock(map: &Writers) -> std::sync::MutexGuard<'_, WriterMap> {
    map.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Starts the feed threads of the session incarnation `handle`: a reader feeding the bridge
/// and a writer served by `on_write`. The bridge verifies the holder token and stores
/// `handle.epoch` as the attach generation (plan §5).
pub(crate) fn attach(handle: SessionHandle, pty: &mut Pty) -> Result<(), String> {
    let (mut reader, mut writer) = pty.take_streams().map_err(|e| e.to_string())?;
    termigator_term_bridge::attach_ghostty_pty_feed(handle.id, handle.epoch, handle.holder_token)
        .map_err(|e| e.what().to_owned())?;
    // The threads capture `(id, epoch)` at spawn: every posted byte and the EOF carry the
    // generation they were read for (plan §5, spawn-captured).
    let (id, epoch) = (handle.id, handle.epoch);
    thread::Builder::new()
        .name(format!("pty-read-{id}"))
        .spawn(move || {
            use io::Read;
            let mut buf = vec![0u8; 64 * 1024];
            loop {
                match reader.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => termigator_term_bridge::feed_ghostty_pty(id, epoch, &buf[..n]),
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    // EIO on Unix, a broken ConPTY pipe: the child side is gone.
                    Err(_) => break,
                }
            }
            termigator_term_bridge::eof_ghostty_pty(id, epoch);
        })
        .map_err(|e| format!("cannot start the pty reader thread: {e}"))?;
    // Bounded in two dimensions (Phase 4): a remote program that stops reading its input
    // (while its output keeps asking the terminal for replies) must not grow the queue
    // without end, neither by chunk count (`WRITE_QUEUE`) nor by bytes (`MAX_QUEUED_BYTES`).
    // Past either limit input is dropped and the caller warns once per overload episode
    // (`InputLane`).
    let (tx, rx) = mpsc::sync_channel::<Vec<u8>>(WRITE_QUEUE);
    let queued = Arc::new(AtomicUsize::new(0));
    let writer_queued = Arc::clone(&queued);
    thread::Builder::new()
        .name(format!("pty-write-{id}"))
        .spawn(move || {
            use io::Write;
            for data in rx {
                let len = data.len();
                let written = writer.write_all(&data);
                // The chunk left the lane when its write returned (failed or not): the byte
                // budget must not keep counting it, or a dead writer would wedge the lane.
                writer_queued.fetch_sub(len, Ordering::Relaxed);
                if written.is_err() {
                    break;
                }
                let _ = writer.flush();
            }
        })
        .map_err(|e| format!("cannot start the pty writer thread: {e}"))?;
    // Replaces the senders of every previous pty of the same session (any epoch), which ends
    // their writer threads; the new one is reachable only under its own `(id, epoch)`.
    {
        let mut map = lock(writers());
        map.retain(|key, _| key.0 != id);
        map.insert(
            (id, epoch),
            InputLane {
                tx,
                queued,
                overloaded: AtomicBool::new(false),
            },
        );
    }
    Ok(())
}

/// Ends the writer thread of exactly the incarnation `(id, epoch)` (its sender is dropped, so
/// it finishes and closes its half); that is also what makes the reader see EOF on Windows,
/// where ConPTY keeps the pipe open after the child exits. Called when the tab closes and
/// when the child is reaped. A stale epoch removes nothing.
pub(crate) fn detach(id: u64, epoch: u64) {
    lock(writers()).remove(&(id, epoch));
}

/// Chunks waiting for a pty writer (each one write from the terminal: keys, a paste, a reply).
/// The byte budget ([`MAX_QUEUED_BYTES`]) bounds memory; this bounds item count.
const WRITE_QUEUE: usize = 4096;

/// Bytes accepted by a lane whose writer thread has not written them yet. The chunk count
/// alone would not bound memory: a paste or a reply is a chunk of any size, so a program that
/// stops reading could still pin unbounded memory through few, large chunks. 4 MiB is far
/// above a normal paste. It caps what may queue behind a chunk the writer has not taken yet; one
/// chunk into an empty lane is taken whole, so a single huge paste is the one case above it.
const MAX_QUEUED_BYTES: usize = 4 * 1024 * 1024;

/// One session's input lane: the bounded chunk queue for its pty writer thread, the bytes
/// accepted but not yet written, and the overload flag of the current episode (Phase 4).
/// Pure Rust, unit-tested without the bridge.
struct InputLane {
    tx: mpsc::SyncSender<Vec<u8>>,
    /// Bytes accepted into the lane and not yet written by the writer thread (`write_all`
    /// returned); shared with that thread, which subtracts each chunk after writing it.
    queued: Arc<AtomicUsize>,
    /// `true` from the first dropped chunk until the lane has fully drained (`queued == 0`);
    /// only then does the next push end the episode, so the caller warns once per episode.
    overloaded: AtomicBool,
}

/// The result of pushing one input chunk onto a lane.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Pushed {
    /// Queued; the writer thread will write it in order.
    Sent,
    /// Dropped: the byte budget or the chunk queue was full (`first` = this push opened the
    /// overload episode, the flag flipped false→true), the lane is in an episode that has not
    /// drained yet (`first: false`), or the writer thread is gone (a closing session — no
    /// warning, nothing left to read the input).
    Rejected { first: bool },
}

impl InputLane {
    /// Never blocks (the GUI thread calls this) and never grows past the byte budget: atomics
    /// and `try_send` only. An episode ends only when everything accepted has been written
    /// (`queued == 0`), so the dropped chunks form one contiguous run.
    fn push(&self, data: &[u8]) -> Pushed {
        let len = data.len();
        if self.overloaded.load(Ordering::Relaxed) {
            // Dropping continues until the writer has flushed everything accepted: nothing
            // gets in while a chunk is still in flight, so nothing interleaves with the dropped run.
            if self.queued.load(Ordering::Relaxed) != 0 {
                return Pushed::Rejected { first: false };
            }
            self.overloaded.store(false, Ordering::Relaxed);
        }
        let queued = self.queued.load(Ordering::Relaxed);
        // An empty lane takes a chunk of any size (a big paste must not regress); otherwise
        // the chunk must fit the budget.
        if queued != 0 && queued.saturating_add(len) > MAX_QUEUED_BYTES {
            let first = !self.overloaded.swap(true, Ordering::Relaxed);
            return Pushed::Rejected { first };
        }
        // Account before sending: the writer may subtract as soon as it receives the chunk,
        // so adding afterwards could wrap the counter through zero.
        self.queued.fetch_add(len, Ordering::Relaxed);
        match self.tx.try_send(data.to_vec()) {
            Ok(()) => Pushed::Sent,
            Err(mpsc::TrySendError::Full(_)) => {
                self.queued.fetch_sub(len, Ordering::Relaxed);
                let first = !self.overloaded.swap(true, Ordering::Relaxed);
                Pushed::Rejected { first }
            }
            // The writer thread is gone: the session is ending, no warning.
            Err(mpsc::TrySendError::Disconnected(_)) => {
                self.queued.fetch_sub(len, Ordering::Relaxed);
                Pushed::Rejected { first: false }
            }
        }
    }
}

/// Input of a feed-mode session, from the bridge (GUI thread). Never blocks: the writer
/// thread does the writing. A stale `(id, epoch)` (W3) has no lane — the bytes are dropped
/// as today, reported as a quiet `Rejected` — and a lane over its chunk or byte budget drops
/// them too, reported so the caller can warn once per overload episode ([`Pushed`]). After a
/// drop the lane stays closed to input until fully drained, so the dropped input is one
/// contiguous run.
pub(crate) fn write(id: u64, epoch: u64, data: &[u8]) -> Pushed {
    // Both the lookup and the push happen under the lock: `detach` may drop the lane
    // between them, and a push on a dropped channel just returns Rejected. Holding the
    // Mutex across `try_send` is safe: `try_send` never blocks.
    lock(writers())
        .get(&(id, epoch))
        .map(|lane| lane.push(data))
        .unwrap_or(Pushed::Rejected { first: false })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A gated writer's fixtures: the lane, the gate, the written chunks, the "queued
    /// decremented" signal and the writer's exit.
    type GatedLane = (
        InputLane,
        mpsc::Sender<()>,
        mpsc::Receiver<Vec<u8>>,
        mpsc::Receiver<()>,
        mpsc::Receiver<()>,
    );

    /// A lane whose writer thread is blocked on a channel nobody reads (the rendezvous
    /// `out` sender): it consumes a chunk from the lane only after a gate, so the test
    /// controls exactly what is accepted and what is dropped. After handing a chunk to
    /// `out` it subtracts it from `queued` and signals `drained`, so the test can wait for
    /// the accounting instead of sleeping.
    fn gated_lane(cap: usize) -> GatedLane {
        let (tx, rx) = mpsc::sync_channel::<Vec<u8>>(cap);
        let queued = Arc::new(AtomicUsize::new(0));
        let writer_queued = Arc::clone(&queued);
        let (gate_tx, gate_rx) = mpsc::channel();
        let (out_tx, out_rx) = mpsc::sync_channel::<Vec<u8>>(0);
        let (drained_tx, drained_rx) = mpsc::channel();
        let (done_tx, done_rx) = mpsc::channel();
        thread::Builder::new()
            .name("test-input-writer".to_owned())
            .spawn(move || {
                loop {
                    if gate_rx.recv().is_err() {
                        break;
                    }
                    match rx.recv() {
                        Ok(data) => {
                            let len = data.len();
                            // The rendezvous send completes when the test has the chunk:
                            // that is this writer's "write", so the bytes leave `queued`.
                            if out_tx.send(data).is_err() {
                                break;
                            }
                            writer_queued.fetch_sub(len, Ordering::Relaxed);
                            if drained_tx.send(()).is_err() {
                                break;
                            }
                        }
                        // The lane is gone: close is not a queue item, it ends the writer.
                        Err(_) => break,
                    }
                }
                let _ = done_tx.send(());
            })
            .expect("test writer thread");
        (
            InputLane {
                tx,
                queued,
                overloaded: AtomicBool::new(false),
            },
            gate_tx,
            out_rx,
            drained_rx,
            done_rx,
        )
    }

    /// Lets the writer take one chunk and waits until both the chunk arrived and `queued`
    /// shows it written (no sleep, no racing the writer thread).
    fn write_one(
        gate: &mpsc::Sender<()>,
        out_rx: &mpsc::Receiver<Vec<u8>>,
        drained_rx: &mpsc::Receiver<()>,
        expected: &[u8],
    ) {
        gate.send(()).expect("gate");
        assert_eq!(out_rx.recv_timeout(TEST_WAIT), Ok(expected.to_vec()));
        drained_rx
            .recv_timeout(TEST_WAIT)
            .expect("queued accounting");
    }

    fn chunk(i: usize) -> Vec<u8> {
        vec![i as u8; 16]
    }

    /// A drop closes the lane until it has fully drained: a partial drain frees a channel
    /// slot but accepts nothing, and the next overflow after a full drain opens a new
    /// episode; accepted chunks arrive in order; dropping the lane ends the writer even
    /// with the queue full.
    #[test]
    fn overflow_reports_first_once_and_recovers_after_a_drain() {
        let (lane, gate, out_rx, drained_rx, done_rx) = gated_lane(2);

        // Fill the chunk queue: two accepted, then the first rejection opens the episode.
        assert_eq!(lane.push(&chunk(0)), Pushed::Sent);
        assert_eq!(lane.push(&chunk(1)), Pushed::Sent);
        assert_eq!(lane.push(&chunk(2)), Pushed::Rejected { first: true });
        assert_eq!(lane.push(&chunk(3)), Pushed::Rejected { first: false });

        // Partial drain: a channel slot is free now, but one accepted chunk is still in
        // flight, so the lane stays closed to input — the dropped run stays contiguous.
        write_one(&gate, &out_rx, &drained_rx, &chunk(0));
        assert_eq!(lane.push(&chunk(4)), Pushed::Rejected { first: false });

        // Full drain: the episode ends with this push, which is accepted.
        write_one(&gate, &out_rx, &drained_rx, &chunk(1));
        assert_eq!(lane.push(&chunk(5)), Pushed::Sent);
        assert_eq!(lane.push(&chunk(6)), Pushed::Sent);
        // The queue is full again: a new episode, reported once.
        assert_eq!(lane.push(&chunk(7)), Pushed::Rejected { first: true });
        assert_eq!(lane.push(&chunk(8)), Pushed::Rejected { first: false });

        // The queue is full here and the writer is gated: dropping the lane (close) still
        // ends the writer — close is never starved by a full queue.
        drop(lane);
        drop(gate);
        assert_eq!(done_rx.recv_timeout(TEST_WAIT), Ok(()));
    }

    /// An empty lane takes a chunk larger than the whole byte budget (a huge paste must not
    /// regress); the very next chunk cannot fit beside it, not even one byte.
    #[test]
    fn an_empty_lane_takes_an_oversized_chunk_and_then_refuses_any_more() {
        let (lane, gate, out_rx, drained_rx, done_rx) = gated_lane(4);
        let big = vec![b'x'; MAX_QUEUED_BYTES + 1024];

        assert_eq!(lane.push(&big), Pushed::Sent);
        // `queued > MAX`, so a single byte does not fit: the first drop opens an episode
        // and the next one, still undrained, does not warn again.
        assert_eq!(lane.push(&[1]), Pushed::Rejected { first: true });
        assert_eq!(lane.push(&[2]), Pushed::Rejected { first: false });

        // Once the big chunk is written the lane reaches `queued == 0`; the next chunk
        // ends the episode and is accepted.
        write_one(&gate, &out_rx, &drained_rx, &big);
        assert_eq!(lane.push(&[3]), Pushed::Sent);

        drop(lane);
        drop(gate);
        assert_eq!(done_rx.recv_timeout(TEST_WAIT), Ok(()));
    }

    /// One contiguous dropped run: once a chunk is dropped, later chunks are dropped even when
    /// the channel and the byte budget have room, until everything accepted was written.
    #[test]
    fn a_drop_closes_the_lane_until_it_is_fully_drained() {
        let (lane, gate, out_rx, drained_rx, done_rx) = gated_lane(4);
        let half = vec![b'a'; MAX_QUEUED_BYTES / 2];
        let second_half = vec![b'b'; MAX_QUEUED_BYTES / 2];

        assert_eq!(lane.push(&half), Pushed::Sent);
        assert_eq!(lane.push(&second_half), Pushed::Sent);
        // The byte budget is full: this drop opens the episode.
        assert_eq!(lane.push(&[1]), Pushed::Rejected { first: true });
        // Only two of four chunk slots are used, yet the small chunk is dropped: input must
        // not get past the lost chunk.
        assert_eq!(lane.push(&[2]), Pushed::Rejected { first: false });

        // A partial drain leaves half the budget free; the lane is still closed.
        write_one(&gate, &out_rx, &drained_rx, &half);
        assert_eq!(lane.push(&[3]), Pushed::Rejected { first: false });

        // Full drain: the next chunk is accepted (and ends the episode).
        write_one(&gate, &out_rx, &drained_rx, &second_half);
        assert_eq!(lane.push(&[4]), Pushed::Sent);

        drop(lane);
        drop(gate);
        assert_eq!(done_rx.recv_timeout(TEST_WAIT), Ok(()));
    }

    /// A writer thread that is already gone rejects quietly: no warning for a session that
    /// is ending.
    #[test]
    fn a_dropped_writer_rejects_quietly() {
        let (tx, rx) = mpsc::sync_channel(2);
        drop(rx);
        let lane = InputLane {
            tx,
            queued: Arc::new(AtomicUsize::new(0)),
            overloaded: AtomicBool::new(false),
        };
        assert_eq!(lane.push(&[1]), Pushed::Rejected { first: false });
        assert_eq!(lane.push(&[2]), Pushed::Rejected { first: false });
    }

    const TEST_WAIT: std::time::Duration = std::time::Duration::from_secs(5);
}
