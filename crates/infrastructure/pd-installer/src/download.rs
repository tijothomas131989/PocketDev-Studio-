//! The download step: into `<id>-<digest>.part`, resumable, hashed as it
//! arrives.

use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek as _, SeekFrom, Write as _};
use std::path::Path;
use std::time::{Duration, Instant};

use pd_crypto::Sha256Stream;
use pd_install::{InstallRequest, Phase};
use pd_ports::CancellationToken;

use crate::fetch::Fetch;
use crate::track::Tracker;

/// Bytes per read.
const CHUNK: usize = 64 * 1024;
/// Report progress at most this often.
const REPORT_EVERY: Duration = Duration::from_millis(100);

/// How a download ended, when it did not deliver the file.
#[derive(Debug)]
pub enum Stop {
    Cancelled,
    /// A reason for the user. `keep`: the part file is sound and a later
    /// attempt resumes from it.
    Failed {
        reason: String,
        keep: bool,
    },
}

/// The whole file, hashed.
#[derive(Debug)]
pub struct Downloaded {
    pub digest: pd_crypto::Digest32,
    pub bytes: u64,
    /// Bytes reused from an earlier attempt.
    pub resumed_from: u64,
}

fn failed(reason: impl Into<String>, keep: bool) -> Stop {
    Stop::Failed {
        reason: reason.into(),
        keep,
    }
}

/// Hashes what an earlier attempt left in `part`.
fn rehash(part: &mut File) -> io::Result<(Sha256Stream, u64)> {
    part.seek(SeekFrom::Start(0))?;
    let mut hash = Sha256Stream::new();
    let mut buf = vec![0u8; CHUNK];
    loop {
        match part.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => hash.update(&buf[..n]),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    let n = hash.bytes_hashed();
    Ok((hash, n))
}

/// Fetches `request`'s artifact into `part`, resuming from what is there
/// when `resume` (and the server agrees).
pub fn download(
    fetch: &dyn Fetch,
    request: &InstallRequest,
    part: &Path,
    resume: bool,
    track: &mut Tracker,
    cancel: &CancellationToken,
) -> Result<Downloaded, Stop> {
    let limit = request.download_limit();
    let io_fail = |e: io::Error| failed(format!("writing the download: {e}"), false);
    let mut file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(part)
        .map_err(io_fail)?;
    let (mut hash, mut have) = if resume {
        rehash(&mut file).map_err(io_fail)?
    } else {
        (Sha256Stream::new(), 0)
    };
    if have > limit {
        // Larger than the file can be: start over.
        hash = Sha256Stream::new();
        have = 0;
    }
    if cancel.is_cancelled() {
        return Err(Stop::Cancelled);
    }
    // Already complete (an earlier attempt failed after downloading): no
    // need for the network. The digest check decides whether it is right.
    if have > 0 && request.artifact.size == Some(have) {
        track
            .set(Phase::Downloading {
                received: have,
                total: Some(have),
                resumed_from: have,
            })
            .map_err(|e| failed(e, false))?;
        return Ok(Downloaded {
            digest: hash.finalize(),
            bytes: have,
            resumed_from: have,
        });
    }
    let body = fetch
        .open(&request.artifact.url, have)
        .map_err(|e| failed(format!("{e}"), have > 0))?;
    if body.start != have {
        // The server sent the whole file: discard what we had.
        tracing::info!(
            target: "pd::install",
            "{}: the server cannot resume; downloading from the start",
            request.id
        );
        hash = Sha256Stream::new();
        have = 0;
    }
    file.set_len(have).map_err(io_fail)?;
    file.seek(SeekFrom::Start(have)).map_err(io_fail)?;
    let resumed_from = have;
    let total = body.total.or(request.artifact.size);
    if let (Some(t), Some(expected)) = (body.total, request.artifact.size)
        && t != expected
    {
        return Err(failed(
            format!("the server's file is {t} bytes, {expected} were expected"),
            false,
        ));
    }
    if total.is_some_and(|t| t > limit) {
        return Err(failed(
            format!("the file is larger than the {limit}-byte limit"),
            false,
        ));
    }
    let phase = |received| Phase::Downloading {
        received,
        total,
        resumed_from,
    };
    track.set(phase(have)).map_err(|e| failed(e, false))?;

    let have = transfer(
        body.reader,
        &mut file,
        &mut hash,
        have,
        limit,
        &phase,
        track,
        cancel,
    )?;
    file.sync_all().map_err(io_fail)?;
    if let Some(t) = total
        && have != t
    {
        return Err(failed(
            format!("the download ended at {have} of {t} bytes"),
            have < t,
        ));
    }
    track.set(phase(have)).map_err(|e| failed(e, false))?;
    Ok(Downloaded {
        digest: hash.finalize(),
        bytes: have,
        resumed_from,
    })
}

/// Copies the body into the file and the hash; returns the file's length.
#[allow(clippy::too_many_arguments)]
fn transfer(
    mut reader: Box<dyn Read + Send>,
    file: &mut File,
    hash: &mut Sha256Stream,
    mut have: u64,
    limit: u64,
    phase: &dyn Fn(u64) -> Phase,
    track: &mut Tracker,
    cancel: &CancellationToken,
) -> Result<u64, Stop> {
    let io_fail = |e: io::Error| failed(format!("writing the download: {e}"), false);
    let mut buf = vec![0u8; CHUNK];
    let mut last = Instant::now();
    loop {
        if cancel.is_cancelled() {
            let _ = file.sync_data();
            return Err(Stop::Cancelled);
        }
        let n = match reader.read(&mut buf) {
            Ok(0) => return Ok(have),
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => {
                let _ = file.sync_data();
                return Err(failed(format!("the download broke off: {e}"), true));
            }
        };
        let after = have + n as u64;
        if after > limit {
            return Err(failed(
                format!("the download grew past the {limit}-byte limit"),
                false,
            ));
        }
        file.write_all(&buf[..n]).map_err(io_fail)?;
        hash.update(&buf[..n]);
        have = after;
        if last.elapsed() >= REPORT_EVERY {
            last = Instant::now();
            track.set(phase(have)).map_err(|e| failed(e, false))?;
        }
    }
}
