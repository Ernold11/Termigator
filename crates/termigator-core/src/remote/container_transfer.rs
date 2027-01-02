//! File transfers over non-interactive container exec. A receiver publishes only after EOF and
//! a complete payload; neither ssh's exit status nor tar's end marker alone proves completeness.

mod archive;

use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use tempfile::{NamedTempFile, TempDir};

use crate::config::doc::Value;
use crate::platform;
use crate::proc::runner::notify_spawn;
use crate::proc::transfer::{self, Event, Supervised, TransferHandle};
use crate::proto::ssh::Env;

use super::containers::{container_of, files_error};
use super::files::err_text;
use super::listing::{Argv, RemoteOps, human_size, quote_bytes};
use super::transfers::{TransferJob, UNKNOWN_PERCENT, ungated_argv};

const ABORT_GRACE: Duration = Duration::from_millis(750);
const HEADER: &[u8] = b"@@TERMIGATOR-CONTAINER@@ ";
const CANCELLED: &str = "Transfer cancelled.";

const UPLOAD_FILE: &[u8] = br#"
mask=$(umask)
umask 077
tmp=$(mktemp -- "${1%/*}/.termigator.XXXXXXXX") || exit 1
trap 'rm -f -- "$tmp"' EXIT
trap 'exit 1' TERM HUP PIPE
cat > "$tmp" || exit 1
[ "$(wc -c < "$tmp")" -eq "$(($2 + 32))" ] && [ "$(tail -c 32 -- "$tmp")" = "$3" ] ||
    { echo 'Incomplete upload.' >&2; exit 1; }
# Cut the marker off the file: BusyBox's head reads ahead, so it cannot split the stream.
dd if=/dev/null of="$tmp" bs=1 seek="$2" 2>/dev/null && [ "$(wc -c < "$tmp")" -eq "$2" ] || exit 1
if [ -L "$1" ] || { [ -e "$1" ] && [ ! -f "$1" ]; }; then
    echo 'The destination is not a regular file.' >&2; exit 1
fi
if [ -f "$1" ]; then
    # Written in place: a new file would lose the owner, and a bind mount cannot be replaced.
    # The space it grows by is taken first, so a full disk leaves the old content whole.
    : >> "$1" || exit 1
    old=$(wc -c < "$1") || exit 1
    trap '' TERM HUP PIPE
    if [ "$2" -gt "$old" ] && ! tail -c "+$((old + 1))" -- "$tmp" >> "$1"; then
        dd if=/dev/null of="$1" bs=1 seek="$old" 2>/dev/null
        echo 'Not saved: the file could not grow. Its old content is unchanged.' >&2; exit 1
    fi
    dd if="$tmp" of="$1" bs=65536 conv=notrunc 2>/dev/null &&
        dd if=/dev/null of="$1" bs=1 seek="$2" 2>/dev/null ||
        { echo 'The file could not be written completely.' >&2; exit 1; }
else
    umask "$mask"
    chmod -- =rw "$tmp" && { [ "$4" = no ] || chmod -- +x "$tmp"; } && mv -- "$tmp" "$1"
fi
"#;

const UPLOAD_FOLDER: &[u8] = br#"
command -v tar >/dev/null 2>&1 || exit 93
mask=$(umask)
umask 077
tmp=$(mktemp -d -- "${1%/*}/.termigator.XXXXXXXX") || exit 1
trap 'rm -rf -- "$tmp"' EXIT
trap 'exit 1' TERM HUP PIPE
cat > "$tmp/archive" || exit 1
[ "$(tail -c 32 -- "$tmp/archive")" = "$2" ] || { echo 'Incomplete upload.' >&2; exit 1; }
size=$(wc -c < "$tmp/archive") || exit 1
umask "$mask"
mkdir -- "$tmp/files" || exit 1
head -c "$((size - 32))" -- "$tmp/archive" | tar -xof - -C "$tmp/files" || exit 1
if [ -L "$1" ] || { [ -e "$1" ] && [ ! -d "$1" ]; }; then
    echo 'The destination is not a folder.' >&2; exit 1
fi
if [ -d "$1" ]; then
    find "$tmp/files" -exec sh -c '
        dest=$1 stage=$2
        shift 2
        for path do
            place=$dest${path#"$stage"}
            if [ -L "$place" ] || { [ -e "$place" ] && [ ! -f "$place" ] && [ ! -d "$place" ]; }; then
                printf "Cannot replace this destination: %s\n" "$place" >&2; exit 1
            fi
            if [ -e "$place" ] &&
                { { [ -d "$path" ] && [ ! -d "$place" ]; } ||
                  { [ ! -d "$path" ] && [ -d "$place" ]; }; }; then
                printf "Cannot replace this destination: %s\n" "$place" >&2; exit 1
            fi
        done
    ' sh "$1" "$tmp/files" {} + || exit 1
    rm -f -- "$tmp/archive" # its space is what the copies need
    cp -R -- "$tmp/files/." "$1/"
else
    mv -- "$tmp/files" "$1"
fi
"#;

const DOWNLOAD: &[u8] = br#"
if [ -f "$1" ]; then
    size=$(wc -c < "$1") || exit 1
    [ -x "$1" ] && kind=program || kind=file
    printf '@@TERMIGATOR-CONTAINER@@ %s %s\n' "$kind" "$size"
    exec cat -- "$1"
elif [ -d "$1" ] && [ ! -L "$1" ]; then
    command -v tar >/dev/null 2>&1 || exit 93
    size=$(du -sk -- "$1" 2>/dev/null) || size=
    printf '@@TERMIGATOR-CONTAINER@@ folder %s\n' "${size%%[!0-9]*}"
    tar -cf - -C "$1" . && printf '%s' "$2"
else
    echo 'The source is not a regular file or folder.' >&2; exit 1
fi
"#;

fn command(
    ops: &RemoteOps<'_>,
    script: &[u8],
    args: &[&[u8]],
    input: bool,
) -> Result<Argv, String> {
    if container_of(ops.conn)?.is_none() {
        return Err("A container connection is required.".to_owned());
    }
    if args.iter().any(|arg| arg.contains(&0)) || !args[0].starts_with(b"/") {
        return Err("A container transfer needs an absolute path without NUL bytes.".to_owned());
    }
    let mut cmd = b"set --".to_vec();
    for arg in args {
        cmd.push(b' ');
        cmd.extend(quote_bytes(arg));
    }
    cmd.push(b';');
    cmd.extend(script);
    ops.exec_with_input(&cmd, input)
}

/// The paths in `job` are exact destinations, resolved when the queue accepts the job.
pub fn start(
    job: TransferJob,
    conn: Value,
    launch: Value,
    sup: Option<Supervised>,
    ungated: bool,
) -> TransferHandle {
    transfer::start_in_process_supervised(sup, move |sup, cancelled, report| {
        let plan = prepare(&job, &conn, &launch, &Env::system(), cancelled);
        let (argv, nonce, source) = match plan {
            Ok(Some(plan)) => plan,
            other => {
                if let Some(s) = &sup {
                    s.supervisor.withdrawn(s.attempt);
                }
                return other.map(|_| note(report, 1));
            }
        };
        let argv = if ungated { ungated_argv(&argv) } else { argv };
        let mut meter = Meter::new(cancelled, report);
        let result = stream(argv, &job, sup, cancelled, |input, output, exited| {
            if let Some((source, size)) = source {
                let input = input.ok_or_else(|| io::Error::other("Missing ssh stdin."))?;
                #[cfg(unix)]
                platform::nonblocking_pipe(&input)?;
                let mut input = UploadInput {
                    input,
                    exited,
                    cancelled,
                };
                let skipped = send(&job.local, source, size, &nonce, &mut input, &mut meter)?;
                Ok(Pending::Upload(skipped))
            } else {
                let file = output.ok_or_else(|| io::Error::other("Missing ssh stdout."))?;
                #[cfg(unix)]
                platform::nonblocking_pipe(&file)?;
                receive(
                    &job.local,
                    &nonce,
                    &mut BufReader::new(Tail { file, exited }),
                    &mut meter,
                )
            }
        });
        let pending = result?;
        check_cancel(cancelled).map_err(|e| e.to_string())?;
        let skipped = pending.publish(&job.local).map_err(|e| e.to_string())?;
        note(report, skipped);
        Ok(())
    })
}

type Source = Option<(Option<File>, u64)>;
type Plan = (Argv, String, Source);

fn prepare(
    job: &TransferJob,
    conn: &Value,
    launch: &Value,
    env: &Env,
    cancelled: &dyn Fn() -> bool,
) -> Result<Option<Plan>, String> {
    check_cancel(cancelled).map_err(|e| e.to_string())?;
    let ops = RemoteOps { conn, launch, env };
    let mut random = [0; 16];
    getrandom::fill(&mut random).map_err(|e| e.to_string())?;
    let nonce = crate::remote::panel::hex(&random);
    let path = job.remote.as_slice();
    let (argv, source) = if job.upload {
        let meta = archive::file_metadata(&job.local).map_err(|e| e.to_string())?;
        if meta.is_dir() {
            let size = archive::size(&job.local, cancelled).map_err(|e| e.to_string())?;
            (
                command(&ops, UPLOAD_FOLDER, &[path, nonce.as_bytes()], true)?,
                Some((None, size)),
            )
        } else if meta.is_file() {
            let file = File::open(&job.local).map_err(|e| e.to_string())?;
            let meta = file.metadata().map_err(|e| e.to_string())?;
            let size = meta.len().to_string();
            // Windows calls every file executable; there the bit says nothing.
            let executable = if cfg!(unix) && platform::is_executable(&job.local) {
                b"yes".as_slice()
            } else {
                b"no"
            };
            (
                command(
                    &ops,
                    UPLOAD_FILE,
                    &[path, size.as_bytes(), nonce.as_bytes(), executable],
                    true,
                )?,
                Some((Some(file), meta.len())),
            )
        } else {
            return Ok(None);
        }
    } else {
        (
            command(&ops, DOWNLOAD, &[path, nonce.as_bytes()], false)?,
            None,
        )
    };
    Ok(Some((argv, nonce, source)))
}

fn send(
    path: &Path,
    file: Option<File>,
    size: u64,
    nonce: &str,
    input: &mut impl Write,
    meter: &mut Meter<'_>,
) -> io::Result<usize> {
    meter.total = Some(size);
    let skipped = if let Some(mut file) = file {
        let copied = io::copy(
            &mut (&mut file).take(size),
            &mut Counted {
                inner: &mut *input,
                meter,
            },
        )?;
        if copied != size || file.metadata()?.len() != size || fs::metadata(path)?.len() != size {
            return Err(io::Error::other(
                "The local file changed size during upload.",
            ));
        }
        0
    } else {
        archive::pack(
            path,
            Counted {
                inner: &mut *input,
                meter,
            },
        )?
    };
    check_cancel(meter.cancelled)?;
    input.write_all(nonce.as_bytes())?;
    Ok(skipped)
}

enum Pending {
    Upload(usize),
    File(NamedTempFile),
    Folder(TempDir, usize),
}

impl Pending {
    fn publish(self, path: &Path) -> io::Result<usize> {
        match self {
            Self::Upload(skipped) => Ok(skipped),
            Self::File(tmp) => {
                if let Ok(old) = path.symlink_metadata()
                    && old.is_file()
                {
                    platform::copy_permissions(tmp.as_file(), &old)?;
                }
                tmp.persist(path)?;
                Ok(0)
            }
            Self::Folder(tmp, skipped) => {
                archive::publish(tmp.path(), path)?;
                Ok(skipped)
            }
        }
    }
}

fn receive(
    path: &Path,
    nonce: &str,
    output: &mut impl BufRead,
    meter: &mut Meter<'_>,
) -> io::Result<Pending> {
    let mut line = Vec::new();
    let mut header = (&mut *output).take(8192);
    let (folder, executable, size) = loop {
        line.clear();
        if header.read_until(b'\n', &mut line)? == 0 {
            return Err(io::Error::other("Missing container transfer header."));
        }
        if let Some(line) = line
            .strip_prefix(HEADER)
            .and_then(|l| l.strip_suffix(b"\n"))
        {
            let (folder, executable, size) = if let Some(size) = line.strip_prefix(b"file ") {
                (false, false, size)
            } else if let Some(size) = line.strip_prefix(b"program ") {
                (false, true, size)
            } else if let Some(size) = line.strip_prefix(b"folder ") {
                (true, true, size)
            } else {
                return Err(io::Error::other("Invalid container transfer header."));
            };
            let size = std::str::from_utf8(size)
                .ok()
                .and_then(|s| s.trim().parse::<u64>().ok());
            break (folder, executable, size);
        }
    };
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut reader = Counted {
        inner: output,
        meter,
    };
    // Private by default, tempfile's modes would stay on what the user gets.
    let mode = platform::new_permissions(executable);
    let mut builder = tempfile::Builder::new();
    builder.prefix(".termigator-");
    if let Some(mode) = mode {
        builder.permissions(mode);
    }
    if folder {
        reader.meter.total = size.and_then(|n| n.checked_mul(1024));
        let temp = builder.tempdir_in(parent)?;
        let skipped = archive::unpack(&mut reader, temp.path())?;
        archive::check_end(&mut reader, nonce.as_bytes())?;
        Ok(Pending::Folder(temp, skipped))
    } else {
        let size = size.ok_or_else(|| io::Error::other("Invalid file size from the container."))?;
        reader.meter.total = Some(size);
        let mut temp = builder.tempfile_in(parent)?;
        if io::copy(&mut reader.take(size.saturating_add(1)), temp.as_file_mut())? != size {
            return Err(io::Error::other(
                "The download did not match the advertised file size.",
            ));
        }
        Ok(Pending::File(temp))
    }
}

fn stream<T>(
    argv: Argv,
    job: &TransferJob,
    sup: Option<Supervised>,
    cancelled: &(dyn Fn() -> bool + Sync),
    work: impl FnOnce(Option<ChildStdin>, Option<File>, &AtomicBool) -> io::Result<T>,
) -> Result<T, String> {
    let mut argv = argv.into_iter().map(platform::os_string_from_vec);
    let mut cmd = Command::new(argv.next().ok_or("Missing ssh command.")?);
    cmd.args(argv)
        .stdin(if job.upload {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::null());
    for (name, value) in &job.env {
        cmd.env(name, platform::os_str_from_bytes(value.expose()));
    }
    platform::background_process(&mut cmd);
    // Descendants of ssh can inherit its output, so nothing here waits for the end of a pipe:
    // the diagnostics go to a private file, and so does the payload with Win32 OpenSSH, which may
    // not exit while its stdout is a pipe. Elsewhere the payload stays in a pipe (see [`Tail`]):
    // a large download must not fill the temporary folder.
    let spool = (|| {
        let out = if job.upload {
            None
        } else if cfg!(unix) {
            cmd.stdout(Stdio::piped());
            None
        } else {
            let temp = NamedTempFile::new()?;
            cmd.stdout(temp.reopen()?);
            Some((temp.reopen()?, temp))
        };
        let err = NamedTempFile::new()?;
        cmd.stderr(err.reopen()?);
        Ok::<_, io::Error>((out.unzip(), err))
    })();
    let ((output, _output_spool), err) = match spool {
        Ok(spool) => spool,
        Err(e) => {
            if let Some(s) = &sup {
                s.supervisor.withdrawn(s.attempt);
            }
            return Err(e.to_string());
        }
    };
    let mut child = match cmd.spawn() {
        Ok(child) => child,
        Err(e) => {
            if let Some(s) = sup {
                s.supervisor.spawn_failed(s.attempt);
            }
            return Err(e.to_string());
        }
    };
    drop(cmd);
    notify_spawn(&child);
    if let Some(s) = &sup {
        s.supervisor
            .spawned(s.attempt, Some(child.id()), s.observed);
    }
    let input = child.stdin.take();
    #[cfg(unix)]
    let output = output.or_else(|| {
        let pipe = child.stdout.take()?;
        Some(File::from(std::os::fd::OwnedFd::from(pipe)))
    });
    let abort = AtomicBool::new(false);
    let exited = AtomicBool::new(false);
    let (result, status) = thread::scope(|scope| {
        let wait = scope.spawn(|| {
            let status = wait_child(child, &abort, cancelled, err.as_file());
            exited.store(true, Ordering::Release);
            status
        });
        let result = work(input, output, &exited);
        abort.store(result.is_err(), Ordering::Relaxed);
        (result, wait.join())
    });
    let status = status
        .map_err(|_| "Could not wait for ssh.")?
        .map_err(|e| e.to_string())?;
    let code = status
        .code()
        .or_else(|| platform::exit_signal(&status).map(|sig| -sig))
        .unwrap_or(1);
    if let Some(s) = sup {
        s.supervisor.exited(s.attempt, code);
    }
    if !status.success() {
        let mut captured = Vec::new();
        err.as_file()
            .take(8192)
            .read_to_end(&mut captured)
            .map_err(|e| e.to_string())?;
        if let Some(message) = files_error(code, &captured) {
            return Err(message.to_owned());
        }
        if !captured.is_empty() || result.is_ok() {
            return Err(err_text(&captured, code));
        }
    }
    result.map_err(|e| e.to_string())
}

struct UploadInput<'a> {
    input: ChildStdin,
    exited: &'a AtomicBool,
    cancelled: &'a dyn Fn() -> bool,
}

impl Write for UploadInput<'_> {
    // Windows never has to wait for the pipe, so there the loop ends in its first turn.
    #[cfg_attr(windows, allow(clippy::never_loop))]
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        loop {
            check_cancel(self.cancelled)?;
            if self.exited.load(Ordering::Acquire) {
                return Err(io::Error::new(
                    io::ErrorKind::BrokenPipe,
                    "SSH closed during upload.",
                ));
            }
            // shortcut: the Windows pipe is blocking; use overlapped I/O if ssh descendants
            // are found to hold stdin open there after the job's process is killed.
            match self.input.write(buf) {
                #[cfg(unix)]
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    platform::wait_for_pipe(&self.input, true)?
                }
                result => return result,
            }
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        self.input.flush()
    }
}

/// What ssh printed, up to its exit, even when something else still holds its stdout open.
struct Tail<'a> {
    file: File,
    exited: &'a AtomicBool,
}

impl Read for Tail<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        loop {
            let ended = self.exited.load(Ordering::Acquire);
            match self.file.read(buf) {
                #[cfg(unix)]
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    if ended {
                        return Ok(0);
                    }
                    platform::wait_for_pipe(&self.file, false)?;
                }
                #[cfg(windows)]
                Ok(0) if !ended && !buf.is_empty() => thread::sleep(Duration::from_millis(20)),
                result => return result,
            }
        }
    }
}

fn wait_child(
    mut child: Child,
    abort: &AtomicBool,
    cancelled: &dyn Fn() -> bool,
    stderr_spool: &File,
) -> io::Result<ExitStatus> {
    let mut stopped = None;
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(status);
        }
        if stderr_spool.metadata().is_ok_and(|m| m.len() > 64 * 1024) {
            platform::group_kill(child.id());
            let _ = child.kill();
            return child.wait();
        }
        if abort.load(Ordering::Relaxed) || cancelled() {
            let since = stopped.get_or_insert_with(Instant::now);
            if since.elapsed() >= ABORT_GRACE {
                platform::group_kill(child.id());
                let _ = child.kill();
                return child.wait();
            }
        }
        thread::sleep(Duration::from_millis(20));
    }
}

fn note(report: &mut dyn FnMut(Event), skipped: usize) {
    if skipped != 0 {
        report(Event::Note {
            message: format!("Skipped {skipped} symbolic links or special files."),
        });
    }
}

fn check_cancel(cancelled: &dyn Fn() -> bool) -> io::Result<()> {
    if cancelled() {
        Err(io::Error::other(CANCELLED))
    } else {
        Ok(())
    }
}

struct Meter<'a> {
    cancelled: &'a dyn Fn() -> bool,
    report: &'a mut dyn FnMut(Event),
    started: Instant,
    told: Option<Instant>,
    done: u64,
    total: Option<u64>,
}

impl<'a> Meter<'a> {
    fn new(cancelled: &'a dyn Fn() -> bool, report: &'a mut dyn FnMut(Event)) -> Self {
        Self {
            cancelled,
            report,
            started: Instant::now(),
            told: None,
            done: 0,
            total: None,
        }
    }

    fn advance(&mut self, n: usize) {
        self.done += n as u64;
        if self
            .told
            .is_some_and(|t| t.elapsed() < Duration::from_millis(100))
        {
            return;
        }
        self.told = Some(Instant::now());
        let size = |n| human_size(i64::try_from(n).unwrap_or(i64::MAX));
        let speed = (self.done as f64 / self.started.elapsed().as_secs_f64().max(0.001)) as u64;
        let remaining = self
            .total
            .and_then(|n| n.saturating_sub(self.done).checked_div(speed));
        (self.report)(Event::Progress {
            percent: self.total.map_or(UNKNOWN_PERCENT, |n| {
                self.done
                    .saturating_mul(100)
                    .checked_div(n)
                    .unwrap_or(100)
                    .min(99) as u8
            }),
            size: size(self.done),
            speed: format!("{}/s", size(speed)),
            eta: remaining.map_or_else(String::new, |n| format!("{:02}:{:02}", n / 60, n % 60)),
        });
    }
}

struct Counted<'a, 'b, T> {
    inner: T,
    meter: &'a mut Meter<'b>,
}

impl<T: Read> Read for Counted<'_, '_, T> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        check_cancel(self.meter.cancelled)?;
        let n = self.inner.read(buf)?;
        self.meter.advance(n);
        Ok(n)
    }
}

impl<T: Write> Write for Counted<'_, '_, T> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        check_cancel(self.meter.cancelled)?;
        let n = self.inner.write(buf)?;
        self.meter.advance(n);
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}
