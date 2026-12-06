//! Saves exported report files into a folder.

use std::io::Write as _;
use std::path::{Path, PathBuf};

use pd_ports::{BoxFuture, ExportFile, ReportExporter};

/// Writes each export file into `dir` (created if needed). Each file is
/// written to a temporary name, flushed to disk and renamed, so a crash
/// never leaves a half-written report under the final name.
#[derive(Debug, Clone)]
pub struct FolderExporter {
    dir: PathBuf,
}

impl FolderExporter {
    #[must_use]
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    /// The user's Downloads folder when it exists, otherwise `fallback`.
    #[must_use]
    pub fn downloads_or(fallback: PathBuf) -> Self {
        let home = if cfg!(windows) {
            std::env::var_os("USERPROFILE")
        } else {
            std::env::var_os("HOME")
        };
        let downloads = home
            .filter(|h| !h.is_empty())
            .map(|h| PathBuf::from(h).join("Downloads"))
            .filter(|d| d.is_dir());
        Self::new(downloads.unwrap_or(fallback))
    }

    fn write_all(&self, files: &[ExportFile]) -> Result<String, String> {
        std::fs::create_dir_all(&self.dir)
            .map_err(|e| format!("cannot create {}: {e}", self.dir.display()))?;
        for f in files {
            write_one(&self.dir, f).map_err(|e| format!("cannot write {}: {e}", f.name))?;
        }
        Ok(self.dir.display().to_string())
    }
}

fn write_one(dir: &Path, file: &ExportFile) -> std::io::Result<()> {
    // Names come from the application, but never let one escape `dir`.
    let name = Path::new(&file.name);
    if name.components().count() != 1 || name.file_name().is_none() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "file name must not contain a path",
        ));
    }
    let target = dir.join(name);
    let tmp = dir.join(format!(".{}.tmp", file.name));
    {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(&file.bytes)?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, &target)
}

impl ReportExporter for FolderExporter {
    fn export(&self, files: Vec<ExportFile>) -> BoxFuture<'_, Result<String, String>> {
        // Two small files: written directly on the calling worker.
        Box::pin(async move { self.write_all(&files) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(name: &str, text: &str) -> ExportFile {
        ExportFile {
            name: name.to_owned(),
            mime: "text/plain",
            bytes: text.as_bytes().to_vec(),
        }
    }

    fn run<T>(f: BoxFuture<'_, T>) -> T {
        let mut f = f;
        match f
            .as_mut()
            .poll(&mut std::task::Context::from_waker(std::task::Waker::noop()))
        {
            std::task::Poll::Ready(v) => v,
            std::task::Poll::Pending => unreachable!("export completes in one poll"),
        }
    }

    #[test]
    fn writes_every_file_and_names_the_folder() {
        let dir = std::env::temp_dir().join(format!("pd-export-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let e = FolderExporter::new(dir.clone());
        let place = run(e.export(vec![file("a.txt", "one"), file("a.json", "{}")]));
        assert_eq!(place.as_deref(), Ok(dir.display().to_string().as_str()));
        assert_eq!(
            std::fs::read_to_string(dir.join("a.txt")).ok().as_deref(),
            Some("one")
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("a.json")).ok().as_deref(),
            Some("{}")
        );
        // No temporary files left behind.
        let names: Vec<String> = std::fs::read_dir(&dir)
            .map(|r| {
                r.filter_map(Result::ok)
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        assert_eq!(names.len(), 2, "{names:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_name_with_a_path_is_refused() {
        let dir = std::env::temp_dir().join(format!("pd-export-bad-{}", std::process::id()));
        let e = FolderExporter::new(dir.clone());
        for bad in ["../escape.txt", "sub/dir.txt", "/abs.txt", ".."] {
            assert!(run(e.export(vec![file(bad, "x")])).is_err(), "{bad}");
        }
        assert!(!dir.parent().is_some_and(|p| p.join("escape.txt").exists()));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
