//! The unpack step: a verified archive into an empty staging directory.
//!
//! Rules, beyond the entry-path checks of `pd_install::archive_path`:
//! - **Never through a link.** Every directory on the way to an entry must
//!   be a real directory this extraction made; a symbolic link (or a file)
//!   in the way fails the install. A link the archive creates (`lib ->
//!   usr/lib`, or a hostile `x -> /`) is written as a link and never
//!   followed. An existing link or file at the entry's own path is removed
//!   first, so it is replaced, not written through.
//! - **Hard links** may only point at a regular file this extraction wrote.
//!   Where the file system refuses hard links (Android app storage can),
//!   the file is copied instead.
//! - **Permissions:** the read/write/execute bits are kept; setuid, setgid
//!   and sticky are dropped. Owners are not changed. Directory modes are
//!   applied last, so a read-only directory can still be filled, and every
//!   directory stays owner-writable: the app owns these files and must be
//!   able to update and remove them, and under PRoot the kernel checks the
//!   app's real user, so a `0555` directory could never be updated by a
//!   package manager running inside the environment.
//! - **Skipped:** device files and FIFOs (an unprivileged app cannot make
//!   them; PRoot provides what a root file system needs), and symbolic links
//!   on Windows. They are counted.
//! - **Limits:** entry count and unpacked bytes, so an archive cannot fill
//!   the device.
//! - **Guest files** (`InstallRequest::files`) are written last, under the
//!   same rules: they replace what the archive put at their path (a link
//!   included) and are never written through a link.

use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufReader, Read, Write as _};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use pd_install::{ArchiveFormat, GuestFile, Limits, Phase, RelPath, archive_path};
use pd_ports::CancellationToken;

use crate::track::Tracker;

const REPORT_EVERY: Duration = Duration::from_millis(100);
const CHUNK: usize = 64 * 1024;

/// Why unpacking stopped.
#[derive(Debug)]
pub enum Stop {
    Cancelled,
    Failed(String),
}

impl From<io::Error> for Stop {
    fn from(e: io::Error) -> Self {
        Self::Failed(e.to_string())
    }
}

/// What was unpacked.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Extracted {
    pub entries: u64,
    pub bytes: u64,
    pub skipped: u64,
}

struct Unpacker<'a> {
    dest: &'a Path,
    limits: Limits,
    track: &'a mut Tracker,
    cancel: &'a CancellationToken,
    done: Extracted,
    /// Regular files written, for hard-link targets.
    files: HashSet<RelPath>,
    /// Directory modes to apply at the end.
    #[cfg_attr(not(unix), allow(dead_code))]
    dir_modes: Vec<(PathBuf, u32)>,
    last: Instant,
}

fn fail<T>(msg: impl Into<String>) -> Result<T, Stop> {
    Err(Stop::Failed(msg.into()))
}

/// `dest` joined with every component of `rel`.
fn join(dest: &Path, rel: &RelPath) -> PathBuf {
    let mut p = dest.to_path_buf();
    p.extend(rel.components());
    p
}

impl Unpacker<'_> {
    fn report(&mut self, force: bool) -> Result<(), Stop> {
        if self.cancel.is_cancelled() {
            return Err(Stop::Cancelled);
        }
        if force || self.last.elapsed() >= REPORT_EVERY {
            self.last = Instant::now();
            self.track
                .set(Phase::Extracting {
                    entries: self.done.entries,
                    bytes: self.done.bytes,
                })
                .map_err(Stop::Failed)?;
        }
        Ok(())
    }

    /// Makes every directory of `components` under `dest`, refusing to pass
    /// through anything that is not a real directory.
    fn dirs<'c>(&self, components: impl Iterator<Item = &'c str>) -> Result<PathBuf, Stop> {
        let mut at = self.dest.to_path_buf();
        for c in components {
            at.push(c);
            match fs::symlink_metadata(&at) {
                Ok(m) if m.file_type().is_dir() => {}
                Ok(_) => {
                    return fail(format!(
                        "{} is a link or a file, and an entry would be written through it",
                        at.strip_prefix(self.dest).unwrap_or(&at).display()
                    ));
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => fs::create_dir(&at)?,
                Err(e) => return Err(e.into()),
            }
        }
        Ok(at)
    }

    /// Makes the entry's parent directories and clears its own path.
    fn prepare(&self, rel: &RelPath) -> Result<PathBuf, Stop> {
        let parts: Vec<&str> = rel.components().collect();
        let (name, parents) = parts
            .split_last()
            .ok_or(Stop::Failed("empty path".into()))?;
        let mut path = self.dirs(parents.iter().copied())?;
        path.push(name);
        match fs::symlink_metadata(&path) {
            Ok(m) if m.file_type().is_dir() => {
                return fail(format!("{rel}: a directory is in the way"));
            }
            // A later entry replaces an earlier one (as tar does); a link
            // is removed, never written through.
            Ok(_) => fs::remove_file(&path)?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
        Ok(path)
    }

    /// Copies `from` into a new file at `to`, within the byte limit.
    fn write_file(&mut self, mut from: impl Read, to: &Path) -> Result<(), Stop> {
        let mut out = OpenOptions::new().write(true).create_new(true).open(to)?;
        let mut buf = vec![0u8; CHUNK];
        loop {
            let n = match from.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return fail(format!("reading the archive: {e}")),
            };
            self.done.bytes += n as u64;
            if self.done.bytes > self.limits.max_unpacked {
                return fail(format!(
                    "the archive unpacks to more than the {}-byte limit",
                    self.limits.max_unpacked
                ));
            }
            out.write_all(&buf[..n])?;
            self.report(false)?;
        }
        Ok(())
    }

    fn entry<R: Read>(&mut self, mut entry: tar::Entry<'_, R>, strip: u32) -> Result<(), Stop> {
        use tar::EntryType as T;
        let kind = entry.header().entry_type();
        if matches!(
            kind,
            T::XGlobalHeader | T::XHeader | T::GNULongName | T::GNULongLink
        ) {
            return Ok(()); // metadata the tar crate already applied
        }
        self.done.entries += 1;
        if self.done.entries > self.limits.max_entries {
            return fail(format!(
                "the archive has more than {} entries",
                self.limits.max_entries
            ));
        }
        let raw = entry.path_bytes();
        let raw = std::str::from_utf8(&raw)
            .map_err(|_| Stop::Failed("an entry's name is not UTF-8".into()))?
            .to_owned();
        let Some(rel) = archive_path(&raw, strip).map_err(|e| Stop::Failed(e.to_string()))? else {
            return Ok(());
        };
        #[cfg(windows)]
        pd_install::windows_safe(&rel).map_err(|e| Stop::Failed(e.to_string()))?;
        let mode = entry.header().mode().unwrap_or(0o644) & 0o777;
        match kind {
            T::Directory => {
                let dir = self.dirs(rel.components())?;
                self.dir_modes.push((dir, mode));
            }
            T::Regular | T::Continuous | T::GNUSparse => {
                let path = self.prepare(&rel)?;
                self.write_file(&mut entry, &path)?;
                set_mode(&path, mode)?;
                self.files.insert(rel);
            }
            T::Symlink => self.symlink(&entry, &rel)?,
            T::Link => {
                let target = entry
                    .link_name_bytes()
                    .and_then(|b| String::from_utf8(b.into_owned()).ok())
                    .ok_or(Stop::Failed(format!("{rel}: a hard link without a target")))?;
                let target = archive_path(&target, strip)
                    .map_err(|e| Stop::Failed(format!("{rel}: {e}")))?
                    .filter(|t| self.files.contains(t))
                    .ok_or(Stop::Failed(format!(
                        "{rel}: a hard link to a file this archive did not write"
                    )))?;
                let path = self.prepare(&rel)?;
                let from = join(self.dest, &target);
                if fs::hard_link(&from, &path).is_err() {
                    // Android app storage may refuse hard links: copy.
                    self.write_file(BufReader::new(File::open(&from)?), &path)?;
                    let mode = fs::metadata(&from)?.permissions();
                    fs::set_permissions(&path, mode)?;
                }
                self.files.insert(rel);
            }
            _ => {
                tracing::debug!(target: "pd::install", "skipped {rel} ({kind:?})");
                self.done.skipped += 1;
            }
        }
        self.report(false)
    }

    #[cfg(unix)]
    fn symlink<R: Read>(&mut self, entry: &tar::Entry<'_, R>, rel: &RelPath) -> Result<(), Stop> {
        let target = entry
            .link_name_bytes()
            .ok_or(Stop::Failed(format!("{rel}: a link without a target")))?;
        if target.is_empty() || target.contains(&0) {
            return fail(format!("{rel}: an empty or invalid link target"));
        }
        let path = self.prepare(rel)?;
        // Written as it is (absolute targets are normal in a root file
        // system), and never followed by this extractor.
        let target = <std::ffi::OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(&target);
        std::os::unix::fs::symlink(target, &path)?;
        Ok(())
    }

    #[cfg(not(unix))]
    // Same signature as the Unix version, which can fail.
    #[allow(clippy::unnecessary_wraps)]
    fn symlink<R: Read>(&mut self, _: &tar::Entry<'_, R>, rel: &RelPath) -> Result<(), Stop> {
        tracing::debug!(target: "pd::install", "skipped the link {rel}: links need privileges here");
        self.done.skipped += 1;
        Ok(())
    }
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt as _;
    fs::set_permissions(path, fs::Permissions::from_mode(mode))
}

#[cfg(not(unix))]
#[allow(clippy::unnecessary_wraps)]
fn set_mode(_: &Path, _: u32) -> io::Result<()> {
    Ok(())
}

/// Unpacks `archive` (already verified) into `dest`, an empty directory.
#[allow(clippy::too_many_arguments)]
pub fn extract(
    archive: &Path,
    format: &ArchiveFormat,
    strip: u32,
    files: &[GuestFile],
    dest: &Path,
    limits: Limits,
    track: &mut Tracker,
    cancel: &CancellationToken,
) -> Result<Extracted, Stop> {
    track
        .set(Phase::Extracting {
            entries: 0,
            bytes: 0,
        })
        .map_err(Stop::Failed)?;
    let file = BufReader::new(File::open(archive)?);
    let mut u = Unpacker {
        dest,
        limits,
        track,
        cancel,
        done: Extracted::default(),
        files: HashSet::new(),
        dir_modes: Vec::new(),
        last: Instant::now(),
    };
    match format {
        ArchiveFormat::File { name } => {
            let rel = archive_path(name, 0)
                .ok()
                .flatten()
                .ok_or(Stop::Failed(format!("invalid file name {name:?}")))?;
            let path = u.prepare(&rel)?;
            u.done.entries = 1;
            u.write_file(file, &path)?;
            set_mode(&path, 0o755)?;
        }
        ArchiveFormat::Tar => unpack(&mut u, tar::Archive::new(file), strip)?,
        ArchiveFormat::TarGz => unpack(
            &mut u,
            tar::Archive::new(flate2::read::MultiGzDecoder::new(file)),
            strip,
        )?,
    }
    for guest in files {
        let rel = guest.rel_path().map_err(|e| Stop::Failed(e.to_string()))?;
        let path = u.prepare(&rel)?;
        u.write_file(guest.contents.as_bytes(), &path)
            .map_err(|stop| match stop {
                Stop::Failed(why) => Stop::Failed(format!("{rel}: {why}")),
                Stop::Cancelled => Stop::Cancelled,
            })?;
        set_mode(&path, guest.mode & 0o777)?;
    }
    // Deepest first, so a read-only parent does not stop its children.
    #[cfg(unix)]
    {
        u.dir_modes
            .sort_by_key(|(p, _)| std::cmp::Reverse(p.components().count()));
        for (dir, mode) in &u.dir_modes {
            set_mode(dir, *mode | 0o700)?;
        }
    }
    u.report(true)?;
    Ok(u.done)
}

fn unpack<R: Read>(
    u: &mut Unpacker<'_>,
    mut archive: tar::Archive<R>,
    strip: u32,
) -> Result<(), Stop> {
    let entries = archive
        .entries()
        .map_err(|e| Stop::Failed(format!("not a tar archive: {e}")))?;
    for entry in entries {
        let entry = entry.map_err(|e| Stop::Failed(format!("the archive is damaged: {e}")))?;
        u.entry(entry, strip)?;
    }
    Ok(())
}

/// Removes `path` and everything under it without following links, making
/// read-only directories writable first (a root file system has some).
pub fn remove_tree(path: &Path) -> io::Result<()> {
    let meta = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    if !meta.file_type().is_dir() {
        return fs::remove_file(path);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        if meta.permissions().mode() & 0o700 != 0o700 {
            fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
        }
    }
    for child in fs::read_dir(path)? {
        remove_tree(&child?.path())?;
    }
    fs::remove_dir(path)
}
