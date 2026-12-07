//! The installer end to end: a real HTTP client against a local server that
//! can break, and archives written byte by byte (hostile ones included).
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::many_single_char_names
)]

use std::collections::HashMap;
use std::io::{BufRead as _, BufReader, Write as _};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use pd_install::{
    ArchiveFormat, Artifact, EnvId, GuestFile, InstallRequest, Limits, Phase, Sha256, Step,
};
use pd_installer::LocalInstaller;
use pd_ports::{CancellationToken, InstallError, Installed};

// ── archives ────────────────────────────────────────────────────────────

const FILE: u8 = b'0';
const HARD: u8 = b'1';
const SYM: u8 = b'2';
const CHAR: u8 = b'3';
const DIR: u8 = b'5';

fn octal(field: &mut [u8], value: u64) {
    let s = format!("{:0width$o}\0", value, width = field.len() - 1);
    field.copy_from_slice(s.as_bytes());
}

/// One ustar entry, with any name at all.
fn entry(out: &mut Vec<u8>, name: &str, kind: u8, link: &str, data: &[u8], mode: u32) {
    let mut h = [0u8; 512];
    h[..name.len()].copy_from_slice(name.as_bytes());
    octal(&mut h[100..108], u64::from(mode));
    octal(&mut h[108..116], 0);
    octal(&mut h[116..124], 0);
    octal(&mut h[124..136], data.len() as u64);
    octal(&mut h[136..148], 1_700_000_000);
    h[148..156].fill(b' ');
    h[156] = kind;
    h[157..157 + link.len()].copy_from_slice(link.as_bytes());
    h[257..263].copy_from_slice(b"ustar\0");
    h[263..265].copy_from_slice(b"00");
    let sum: u32 = h.iter().map(|&b| u32::from(b)).sum();
    let s = format!("{sum:06o}\0 ");
    h[148..156].copy_from_slice(s.as_bytes());
    out.extend_from_slice(&h);
    out.extend_from_slice(data);
    out.resize(out.len().div_ceil(512) * 512, 0);
}

struct Tar(Vec<u8>);

impl Tar {
    fn new() -> Self {
        Self(Vec::new())
    }
    fn dir(mut self, name: &str, mode: u32) -> Self {
        entry(&mut self.0, name, DIR, "", b"", mode);
        self
    }
    fn file(mut self, name: &str, data: &[u8], mode: u32) -> Self {
        entry(&mut self.0, name, FILE, "", data, mode);
        self
    }
    fn link(mut self, name: &str, kind: u8, target: &str) -> Self {
        entry(&mut self.0, name, kind, target, b"", 0o777);
        self
    }
    fn gz(mut self) -> Vec<u8> {
        self.0.extend_from_slice(&[0u8; 1024]);
        let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        e.write_all(&self.0).unwrap();
        e.finish().unwrap()
    }
}

/// A small root file system: links, a hard link, an executable, a setuid
/// file, a device and a read-only directory with contents.
/// A name with a colon, as Perl's man pages have: fine on Unix, refused on
/// Windows (see `hostile_archives_are_refused`).
const MAN_PAGE: &str = if cfg!(windows) {
    "./usr/share/man/man3/File-Spec.3pm.gz"
} else {
    "./usr/share/man/man3/File::Spec.3pm.gz"
};

fn rootfs(version: &str) -> Vec<u8> {
    Tar::new()
        .dir("./", 0o755)
        .dir("./usr/", 0o755)
        .dir("./usr/bin/", 0o755)
        .file("./usr/bin/hello", b"#!/bin/sh\necho hello\n", 0o755)
        .file("./usr/bin/su", b"setuid", 0o4755)
        .link("./bin", SYM, "usr/bin")
        .link("./usr/bin/hi", HARD, "./usr/bin/hello")
        .link("./etc-abs", SYM, "/etc")
        .dir("./etc/", 0o755)
        .file("./etc/version", version.as_bytes(), 0o644)
        .file(MAN_PAGE, b"man", 0o644)
        .link("./dev-null", CHAR, "")
        .dir("./ro/", 0o555)
        .file("./ro/inside", b"x", 0o444)
        .gz()
}

/// Incompressible bytes (xorshift), so archives keep their size.
fn noise(len: usize, seed: u64) -> Vec<u8> {
    let mut x = seed | 1;
    (0..len)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x.to_le_bytes()[3]
        })
        .collect()
}

// ── server ──────────────────────────────────────────────────────────────

#[derive(Clone, Default)]
struct Behaviour {
    /// Ignore Range headers (always send the whole file).
    no_ranges: bool,
    /// On the first request, close after this many body bytes.
    cut_first_after: Option<usize>,
    /// Send the body in 4 KiB pieces, this long apart.
    trickle: Option<Duration>,
    /// Claim this Content-Length (and send that much, padded).
    claim_length: Option<usize>,
}

struct Server {
    base: String,
    /// The Range header of each request (None: no Range).
    ranges: Arc<Mutex<Vec<Option<String>>>>,
    files: Arc<Mutex<HashMap<String, Vec<u8>>>>,
}

impl Server {
    fn start(b: Behaviour) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
        let ranges = Arc::new(Mutex::new(Vec::new()));
        let files: Arc<Mutex<HashMap<String, Vec<u8>>>> = Arc::default();
        let (r, f) = (Arc::clone(&ranges), Arc::clone(&files));
        let count = Arc::new(AtomicUsize::new(0));
        std::thread::spawn(move || {
            for conn in listener.incoming() {
                let Ok(mut conn) = conn else { continue };
                let (r, f, b) = (Arc::clone(&r), Arc::clone(&f), b.clone());
                let n = count.fetch_add(1, Ordering::SeqCst);
                std::thread::spawn(move || {
                    let mut reader = BufReader::new(conn.try_clone().unwrap());
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    let path = line.split(' ').nth(1).unwrap_or("/").to_owned();
                    let mut range = None;
                    loop {
                        let mut h = String::new();
                        if reader.read_line(&mut h).unwrap_or(0) == 0 || h == "\r\n" {
                            break;
                        }
                        if let Some(v) = h.to_ascii_lowercase().strip_prefix("range:") {
                            range = Some(v.trim().to_owned());
                        }
                    }
                    r.lock().unwrap().push(range.clone());
                    let Some(data) = f.lock().unwrap().get(&path).cloned() else {
                        let _ = conn.write_all(
                            b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                        );
                        return;
                    };
                    let start: usize = range
                        .as_deref()
                        .filter(|_| !b.no_ranges)
                        .and_then(|v| v.strip_prefix("bytes="))
                        .and_then(|v| v.strip_suffix('-'))
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(0);
                    let head = if start >= data.len() && start > 0 {
                        let _ = write!(
                            conn,
                            "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                            data.len()
                        );
                        return;
                    } else if start > 0 {
                        format!(
                            "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {start}-{}/{}\r\n",
                            data.len() - 1,
                            data.len()
                        )
                    } else {
                        "HTTP/1.1 200 OK\r\n".to_owned()
                    };
                    let mut body = data[start..].to_vec();
                    if let Some(len) = b.claim_length {
                        body.resize(len, b'!');
                    }
                    let _ = write!(
                        conn,
                        "{head}Content-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    if n == 0
                        && let Some(cut) = b.cut_first_after
                    {
                        let _ = conn.write_all(&body[..cut.min(body.len())]);
                        return;
                    }
                    for piece in body.chunks(4096) {
                        if conn.write_all(piece).is_err() {
                            return;
                        }
                        if let Some(t) = b.trickle {
                            std::thread::sleep(t);
                        }
                    }
                });
            }
        });
        Self {
            base,
            ranges,
            files,
        }
    }

    fn put(&self, path: &str, data: Vec<u8>) -> String {
        self.files.lock().unwrap().insert(path.to_owned(), data);
        format!("{}{path}", self.base)
    }

    fn ranges(&self) -> Vec<Option<String>> {
        self.ranges.lock().unwrap().clone()
    }
}

// ── helpers ─────────────────────────────────────────────────────────────

fn temp_root(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("pd-installer-{name}-{}", std::process::id()));
    let _ = pd_installer::extract::remove_tree(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn request(id: &str, url: &str, data: &[u8], format: ArchiveFormat) -> InstallRequest {
    InstallRequest {
        id: EnvId::new(id).unwrap(),
        name: format!("Test {id}"),
        version: "1".into(),
        artifact: Artifact {
            url: url.into(),
            sha256: Sha256::from_bytes(*pd_crypto::sha256(data).as_bytes()),
            size: Some(data.len() as u64),
            format,
            strip_components: 0,
        },
        limits: Limits::default(),
        files: Vec::new(),
    }
}

type Phases = Arc<Mutex<Vec<Phase>>>;

fn install(
    inst: &LocalInstaller,
    req: &InstallRequest,
) -> (Result<Installed, InstallError>, Vec<Phase>) {
    install_with(inst, req, &CancellationToken::new())
}

fn install_with(
    inst: &LocalInstaller,
    req: &InstallRequest,
    cancel: &CancellationToken,
) -> (Result<Installed, InstallError>, Vec<Phase>) {
    let phases: Phases = Arc::default();
    let p = Arc::clone(&phases);
    let result = inst.install_blocking(
        req,
        Arc::new(move |ph: &Phase| p.lock().unwrap().push(ph.clone())),
        cancel,
    );
    let phases = phases.lock().unwrap().clone();
    (result, phases)
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn leftovers(root: &Path, sub: &str) -> Vec<String> {
    std::fs::read_dir(root.join(sub))
        .map(|d| {
            d.flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default()
}

// ── tests ───────────────────────────────────────────────────────────────

#[test]
fn installs_a_root_file_system() {
    let server = Server::start(Behaviour::default());
    let data = rootfs("v1");
    let url = server.put("/rootfs.tar.gz", data.clone());
    let root = temp_root("rootfs");
    let inst = LocalInstaller::new(&root);
    let (result, phases) = install(&inst, &request("ubuntu", &url, &data, ArchiveFormat::TarGz));
    let done = result.unwrap();

    let env = inst.env_dir(&EnvId::new("ubuntu").unwrap());
    assert_eq!(read(&env.join("etc/version")), "v1");
    assert_eq!(read(&env.join("usr/bin/hi")), "#!/bin/sh\necho hello\n");
    assert_eq!(read(&env.join(&MAN_PAGE[2..])), "man");
    assert_eq!(done.download_bytes, data.len() as u64);
    assert_eq!(
        done.path,
        std::fs::canonicalize(&env).unwrap().to_string_lossy()
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = |p: &str| std::fs::metadata(env.join(p)).unwrap().permissions().mode() & 0o7777;
        assert_eq!(mode("usr/bin/hello"), 0o755, "executable bit kept");
        assert_eq!(mode("usr/bin/su"), 0o755, "setuid dropped");
        // Filled although read-only, then owner-writable (see extract.rs).
        assert_eq!(mode("ro"), 0o755);
        assert_eq!(mode("ro/inside"), 0o444);
        assert_eq!(
            std::fs::read_link(env.join("bin")).unwrap(),
            Path::new("usr/bin")
        );
        assert_eq!(
            std::fs::read_link(env.join("etc-abs")).unwrap(),
            Path::new("/etc")
        );
        assert_eq!(read(&env.join("bin/hello")), "#!/bin/sh\necho hello\n");
        assert_eq!(done.skipped, 1, "the device file");
    }
    assert!(!env.join("dev-null").exists());
    // Every phase in order, ending installed; nothing left behind.
    assert_eq!(
        phases.first(),
        Some(&Phase::Downloading {
            received: 0,
            total: Some(data.len() as u64),
            resumed_from: 0
        })
    );
    assert!(phases.contains(&Phase::Verifying));
    assert!(
        phases
            .iter()
            .any(|p| matches!(p, Phase::Extracting { entries, .. } if *entries > 0))
    );
    assert_eq!(
        &phases[phases.len() - 2..],
        [Phase::Committing, Phase::Installed]
    );
    for sub in ["downloads", "staging", "old", "trash"] {
        assert_eq!(leftovers(&root, sub), Vec::<String>::new(), "{sub}");
    }

    // Removal, read-only directory included.
    inst.remove_blocking(&EnvId::new("ubuntu").unwrap())
        .unwrap();
    assert!(!env.exists());
    inst.remove_blocking(&EnvId::new("ubuntu").unwrap())
        .unwrap();
}

#[test]
fn a_broken_download_resumes_where_it_stopped() {
    let server = Server::start(Behaviour {
        cut_first_after: Some(100_000),
        ..Behaviour::default()
    });
    // Incompressible, so the archive is large enough to cut.
    let noise = noise(400_000, 0x9e37_79b9);
    let data = Tar::new().file("noise.bin", &noise, 0o644).gz();
    let url = server.put("/big.tar.gz", data.clone());
    let root = temp_root("resume");
    let inst = LocalInstaller::new(&root);
    let req = request("big", &url, &data, ArchiveFormat::TarGz);

    let (first, phases) = install(&inst, &req);
    assert!(
        matches!(
            &first,
            Err(InstallError::Failed {
                step: Step::Download,
                rolled_back: true,
                ..
            })
        ),
        "{first:?}"
    );
    assert!(matches!(
        phases.last(),
        Some(Phase::Failed {
            step: Step::Download,
            ..
        })
    ));
    let part = root
        .join("downloads")
        .join(format!("big-{}.part", req.artifact.sha256.short()));
    assert_eq!(
        std::fs::metadata(&part).unwrap().len(),
        100_000,
        "kept to resume"
    );
    assert!(!inst.env_dir(&req.id).exists());

    let (second, phases) = install(&inst, &req);
    second.unwrap();
    assert_eq!(server.ranges(), [None, Some("bytes=100000-".into())]);
    assert!(matches!(
        phases[0],
        Phase::Downloading {
            resumed_from: 100_000,
            ..
        }
    ));
    assert_eq!(
        std::fs::read(inst.env_dir(&req.id).join("noise.bin")).unwrap(),
        noise
    );
    assert!(!part.exists());
}

#[test]
fn a_server_without_ranges_sends_it_all_again() {
    let server = Server::start(Behaviour {
        cut_first_after: Some(3_000),
        no_ranges: true,
        ..Behaviour::default()
    });
    let data = Tar::new().file("n", &noise(20_000, 7), 0o644).gz();
    let url = server.put("/r.tar.gz", data.clone());
    let root = temp_root("noranges");
    let inst = LocalInstaller::new(&root);
    let req = request("r", &url, &data, ArchiveFormat::TarGz);
    assert!(install(&inst, &req).0.is_err());
    let (ok, phases) = install(&inst, &req);
    ok.unwrap();
    assert_eq!(server.ranges(), [None, Some("bytes=3000-".into())]);
    // It asked to resume, got the whole file, and started over.
    assert!(matches!(
        phases[0],
        Phase::Downloading {
            resumed_from: 0,
            received: 0,
            ..
        }
    ));
}

#[test]
fn a_damaged_partial_download_is_fetched_again_once() {
    let server = Server::start(Behaviour::default());
    let data = rootfs("v1");
    let url = server.put("/r.tar.gz", data.clone());
    let root = temp_root("damaged");
    let inst = LocalInstaller::new(&root);
    let req = request("r", &url, &data, ArchiveFormat::TarGz);
    // A part file from "an earlier attempt", with wrong bytes.
    std::fs::create_dir_all(root.join("downloads")).unwrap();
    let part = root
        .join("downloads")
        .join(format!("r-{}.part", req.artifact.sha256.short()));
    std::fs::write(&part, vec![b'X'; 500]).unwrap();
    let (ok, phases) = install(&inst, &req);
    ok.unwrap();
    assert_eq!(server.ranges(), [Some("bytes=500-".into()), None]);
    assert_eq!(phases.iter().filter(|p| **p == Phase::Verifying).count(), 2);
}

#[test]
fn a_complete_download_is_not_fetched_again() {
    let server = Server::start(Behaviour::default());
    let data = rootfs("v1");
    let url = server.put("/r.tar.gz", data.clone());
    let root = temp_root("complete");
    let inst = LocalInstaller::new(&root);
    let mut req = request("r", &url, &data, ArchiveFormat::TarGz);
    req.limits.max_entries = 3; // fails after the download
    assert!(matches!(
        install(&inst, &req).0,
        Err(InstallError::Failed {
            step: Step::Extract,
            ..
        })
    ));
    req.limits = Limits::default();
    install(&inst, &req).0.unwrap();
    assert_eq!(server.ranges(), [None], "one request in all");
}

#[test]
fn a_wrong_digest_installs_nothing_and_keeps_the_old_version() {
    let server = Server::start(Behaviour::default());
    let v1 = rootfs("v1");
    let url1 = server.put("/v1.tar.gz", v1.clone());
    let root = temp_root("digest");
    let inst = LocalInstaller::new(&root);
    install(&inst, &request("e", &url1, &v1, ArchiveFormat::TarGz))
        .0
        .unwrap();

    let v2 = rootfs("v2");
    let url2 = server.put("/v2.tar.gz", v2.clone());
    let mut bad = request("e", &url2, &v2, ArchiveFormat::TarGz);
    bad.artifact.sha256 = Sha256::from_bytes([7; 32]);
    let (err, phases) = install(&inst, &bad);
    match err {
        Err(InstallError::Failed {
            step: Step::Verify,
            reason,
            rolled_back: true,
        }) => {
            assert!(
                reason.contains(&pd_crypto::sha256(&v2).to_hex()),
                "{reason}"
            );
        }
        other => panic!("{other:?}"),
    }
    assert!(
        !phases.iter().any(|p| matches!(p, Phase::Extracting { .. })),
        "never unpacked"
    );
    let env = inst.env_dir(&bad.id);
    assert_eq!(read(&env.join("etc/version")), "v1");
    assert_eq!(
        leftovers(&root, "downloads"),
        Vec::<String>::new(),
        "bad file deleted"
    );

    // A good v2 replaces v1.
    install(&inst, &request("e", &url2, &v2, ArchiveFormat::TarGz))
        .0
        .unwrap();
    assert_eq!(read(&env.join("etc/version")), "v2");
    assert_eq!(leftovers(&root, "old"), Vec::<String>::new());
}

#[test]
fn a_lying_server_is_stopped() {
    let server = Server::start(Behaviour {
        claim_length: Some(50_000),
        ..Behaviour::default()
    });
    let data = rootfs("v1");
    let url = server.put("/r.tar.gz", data.clone());
    let root = temp_root("liar");
    let inst = LocalInstaller::new(&root);
    let err = install(&inst, &request("r", &url, &data, ArchiveFormat::TarGz)).0;
    assert!(
        matches!(&err, Err(InstallError::Failed { step: Step::Download, reason, .. }) if reason.contains("50000 bytes")),
        "{err:?}"
    );
    // Without a known size, the general limit stops it.
    let mut unknown = request("r", &url, &data, ArchiveFormat::TarGz);
    unknown.artifact.size = None;
    unknown.limits.max_download = 10_000;
    let err = install(&inst, &unknown).0;
    assert!(
        matches!(
            &err,
            Err(InstallError::Failed {
                step: Step::Download,
                ..
            })
        ),
        "{err:?}"
    );
}

/// Archives that try to write outside the destination. Each fails, writes
/// nothing outside, and leaves the installed version alone.
#[test]
fn hostile_archives_are_refused() {
    let server = Server::start(Behaviour::default());
    let root = temp_root("hostile");
    let inst = LocalInstaller::new(&root);
    let good = rootfs("good");
    let url = server.put("/good.tar.gz", good.clone());
    install(&inst, &request("victim", &url, &good, ArchiveFormat::TarGz))
        .0
        .unwrap();
    let outside = root.join("outside");
    std::fs::create_dir_all(&outside).unwrap();

    let mut cases: Vec<(&str, Vec<u8>, &str)> = vec![
        (
            "parent",
            Tar::new().file("../../outside/pwned", b"x", 0o644).gz(),
            "leaves the destination",
        ),
        (
            "absolute",
            Tar::new().file("/tmp/pwned", b"x", 0o644).gz(),
            "absolute",
        ),
        (
            "drive",
            Tar::new().file("C:/pwned", b"x", 0o644).gz(),
            "drive",
        ),
        (
            "through-link",
            Tar::new()
                .link("escape", SYM, outside.to_str().unwrap())
                .file("escape/pwned", b"x", 0o644)
                .gz(),
            "link or a file",
        ),
        (
            "through-relative-link",
            Tar::new()
                .dir("a/", 0o755)
                .link("a/up", SYM, "../../../outside")
                .file("a/up/pwned", b"x", 0o644)
                .gz(),
            "link or a file",
        ),
        (
            "hardlink-out",
            Tar::new().link("h", HARD, "/etc/passwd").gz(),
            "absolute",
        ),
        (
            "hardlink-unknown",
            Tar::new().link("h", HARD, "never-written").gz(),
            "did not write",
        ),
        (
            "bomb",
            Tar::new().file("zeros", &vec![0u8; 300_000], 0o644).gz(),
            "limit",
        ),
        ("not-an-archive", b"this is not gzip".to_vec(), ""),
    ];
    if cfg!(windows) {
        // Links are skipped on Windows, so these archives only make a
        // folder inside the tree: harmless, and not refused.
        cases.retain(|(name, ..)| !name.starts_with("through-"));
        cases.push((
            "windows-name",
            Tar::new().file("man/File::Spec.3pm.gz", b"x", 0o644).gz(),
            "cannot be written on Windows",
        ));
    }
    for (name, data, why) in cases {
        let url = server.put(&format!("/{name}"), data.clone());
        let mut req = request("victim", &url, &data, ArchiveFormat::TarGz);
        req.limits.max_unpacked = 200_000;
        let err = install(&inst, &req).0;
        match &err {
            Err(InstallError::Failed {
                step: Step::Extract,
                reason,
                rolled_back: true,
            }) => {
                assert!(reason.contains(why), "{name}: {reason}");
            }
            other => panic!("{name}: {other:?}"),
        }
        assert_eq!(
            leftovers(&root, "outside"),
            Vec::<String>::new(),
            "{name} wrote outside"
        );
        assert!(!Path::new("/tmp/pwned").exists());
        assert_eq!(leftovers(&root, "staging"), Vec::<String>::new(), "{name}");
        assert_eq!(
            read(&inst.env_dir(&req.id).join("etc/version")),
            "good",
            "{name} touched the installed version"
        );
    }
}

#[test]
fn cancelling_keeps_the_download_for_later() {
    let server = Server::start(Behaviour {
        trickle: Some(Duration::from_millis(20)),
        ..Behaviour::default()
    });
    let noise = noise(200_000, 0x9e37_79b9);
    let data = Tar::new().file("n", &noise, 0o644).gz();
    let url = server.put("/slow.tar.gz", data.clone());
    let root = temp_root("cancel");
    let inst = LocalInstaller::new(&root);
    let req = request("slow", &url, &data, ArchiveFormat::TarGz);
    let cancel = CancellationToken::new();
    let c = cancel.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        c.cancel();
    });
    let (err, phases) = install_with(&inst, &req, &cancel);
    assert!(
        matches!(
            err,
            Err(InstallError::Cancelled {
                step: Step::Download
            })
        ),
        "{err:?}"
    );
    assert_eq!(
        phases.last(),
        Some(&Phase::Cancelled {
            step: Step::Download
        })
    );
    let part = root
        .join("downloads")
        .join(format!("slow-{}.part", req.artifact.sha256.short()));
    let kept = std::fs::metadata(&part).unwrap().len();
    assert!(kept > 0 && kept < data.len() as u64, "{kept}");
    install(&inst, &req).0.unwrap();
    assert_eq!(server.ranges()[1], Some(format!("bytes={kept}-")));
}

#[test]
fn one_install_per_environment_at_a_time() {
    let server = Server::start(Behaviour {
        trickle: Some(Duration::from_millis(20)),
        ..Behaviour::default()
    });
    let noise = noise(100_000, 0x9e37_79b9);
    let data = Tar::new().file("n", &noise, 0o644).gz();
    let url = server.put("/slow.tar.gz", data.clone());
    let root = temp_root("busy");
    let inst = Arc::new(LocalInstaller::new(&root));
    let req = request("busy", &url, &data, ArchiveFormat::TarGz);
    let (i2, r2) = (Arc::clone(&inst), req.clone());
    let first = std::thread::spawn(move || install(&i2, &r2).0);
    std::thread::sleep(Duration::from_millis(200));
    assert!(matches!(install(&inst, &req).0, Err(InstallError::Busy(_))));
    assert!(matches!(
        inst.remove_blocking(&req.id),
        Err(InstallError::Busy(_))
    ));
    first.join().unwrap().unwrap();
}

#[test]
fn an_interrupted_swap_is_repaired() {
    let root = temp_root("crash");
    let inst = LocalInstaller::new(&root);
    let id = EnvId::new("crashed").unwrap();
    // A crash between the two renames: the old version is in old/, nothing
    // in envs/, and staging/ holds a half-unpacked new one.
    std::fs::create_dir_all(root.join("old/crashed")).unwrap();
    std::fs::write(root.join("old/crashed/marker"), "previous").unwrap();
    std::fs::create_dir_all(root.join("staging/crashed")).unwrap();
    std::fs::create_dir_all(root.join("envs")).unwrap();
    // Any operation on the id repairs first. A busy-free removal of another
    // id does not touch it.
    inst.remove_blocking(&EnvId::new("other").unwrap()).unwrap();
    assert!(root.join("old/crashed").exists());

    let server = Server::start(Behaviour::default());
    let data = b"payload".to_vec();
    let url = server.put("/f", data.clone());
    // A failing install still repairs, then rolls back its own attempt.
    let mut req = request(
        "crashed",
        &url,
        &data,
        ArchiveFormat::File {
            name: "tool".into(),
        },
    );
    req.artifact.sha256 = Sha256::from_bytes([0; 32]);
    assert!(install(&inst, &req).0.is_err());
    assert_eq!(read(&inst.env_dir(&id).join("marker")), "previous");
    assert_eq!(leftovers(&root, "old"), Vec::<String>::new());
    assert_eq!(leftovers(&root, "staging"), Vec::<String>::new());

    let req = request(
        "crashed",
        &url,
        &data,
        ArchiveFormat::File {
            name: "tool".into(),
        },
    );
    install(&inst, &req).0.unwrap();
    assert_eq!(read(&inst.env_dir(&id).join("tool")), "payload");
    assert!(!inst.env_dir(&id).join("marker").exists(), "replaced");
}

#[test]
fn requests_are_checked_first() {
    let root = temp_root("invalid");
    let inst = LocalInstaller::new(&root);
    let req = request("x", "http://example.com/x", b"x", ArchiveFormat::Tar);
    assert!(matches!(
        install(&inst, &req).0,
        Err(InstallError::Invalid(_))
    ));
    let missing = request("x", "http://127.0.0.1:9/none", b"x", ArchiveFormat::Tar);
    assert!(matches!(
        install(&inst, &missing).0,
        Err(InstallError::Failed {
            step: Step::Download,
            ..
        })
    ));
}

#[test]
fn guest_files_replace_what_the_archive_has_and_never_follow_links() {
    let server = Server::start(Behaviour::default());
    let root = temp_root("guest-files");
    let outside = root.join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("resolv.conf"), "host's own").unwrap();
    let outside_abs = std::fs::canonicalize(&outside).unwrap();
    let target = outside_abs
        .join("resolv.conf")
        .to_string_lossy()
        .into_owned();
    // Ubuntu cloud images link resolv.conf to systemd's; here the link
    // points at a file outside the environment.
    let data = Tar::new()
        .dir("./", 0o755)
        .dir("./etc/", 0o755)
        .file("./etc/hosts", b"archive's hosts\n", 0o600)
        .link("./etc/resolv.conf", SYM, &target)
        .link("./conf", SYM, &outside_abs.to_string_lossy())
        .gz();
    let url = server.put("/guest.tar.gz", data.clone());
    let inst = LocalInstaller::new(&root);
    let mut req = request("guest", &url, &data, ArchiveFormat::TarGz);
    req.files = vec![
        GuestFile::new("etc/resolv.conf", "nameserver 1.1.1.1\n"),
        GuestFile::new("etc/hosts", "127.0.0.1 localhost\n"),
        GuestFile {
            mode: 0o755,
            ..GuestFile::new("etc/new/hello", "#!/bin/sh\n")
        },
    ];
    install(&inst, &req).0.unwrap();
    let env = inst.env_dir(&EnvId::new("guest").unwrap());
    assert_eq!(read(&env.join("etc/resolv.conf")), "nameserver 1.1.1.1\n");
    assert_eq!(read(&env.join("etc/hosts")), "127.0.0.1 localhost\n");
    assert_eq!(read(&env.join("etc/new/hello")), "#!/bin/sh\n");
    assert_eq!(read(&outside.join("resolv.conf")), "host's own");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let meta = |p: &str| std::fs::symlink_metadata(env.join(p)).unwrap();
        assert!(
            meta("etc/resolv.conf").file_type().is_file(),
            "link replaced"
        );
        assert_eq!(meta("etc/hosts").permissions().mode() & 0o777, 0o644);
        assert_eq!(meta("etc/new/hello").permissions().mode() & 0o777, 0o755);
    }

    // A guest file under a link the archive made is refused: nothing is
    // written outside, and the installed version stays.
    #[cfg(unix)]
    {
        req.files = vec![GuestFile::new("conf/resolv.conf", "hostile")];
        let (result, _) = install(&inst, &req);
        assert!(
            matches!(
                result,
                Err(InstallError::Failed {
                    step: Step::Extract,
                    ..
                })
            ),
            "{result:?}"
        );
        assert_eq!(read(&outside.join("resolv.conf")), "host's own");
        assert_eq!(read(&env.join("etc/hosts")), "127.0.0.1 localhost\n");
        assert_eq!(leftovers(&root, "staging"), Vec::<String>::new());
    }

    // Unsafe paths are refused before anything is downloaded.
    req.files = vec![GuestFile::new("../escape", "x")];
    assert!(matches!(
        install(&inst, &req).0,
        Err(InstallError::Invalid(_))
    ));
}
