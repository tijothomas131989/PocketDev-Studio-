#![allow(clippy::unwrap_used, clippy::panic)]

use pd_core::Timestamp;

use super::*;

const DIGEST: &str = "2c26b46b68ffc68ff99b453c1d30413413422d706483bfa0f98a5e886266e7ae";

fn request(url: &str) -> InstallRequest {
    InstallRequest {
        id: EnvId::new("ubuntu-24-04").unwrap(),
        name: "Ubuntu 24.04 base".into(),
        version: "24.04.3".into(),
        artifact: Artifact {
            url: url.into(),
            sha256: Sha256::from_hex(DIGEST).unwrap(),
            size: Some(30 << 20),
            format: ArchiveFormat::TarGz,
            strip_components: 0,
        },
        limits: Limits::default(),
        files: Vec::new(),
    }
}

#[test]
fn ids_are_safe_directory_names() {
    for good in ["ubuntu-24-04", "node22", "a", &"x".repeat(64)] {
        assert!(EnvId::new(good).is_ok(), "{good}");
    }
    for bad in [
        "",
        "-x",
        "Ubuntu",
        "a b",
        "a/b",
        "..",
        "a.b",
        "a_b",
        "é",
        &"x".repeat(65),
    ] {
        assert!(EnvId::new(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn digests_round_trip_and_reject_junk() {
    let d = Sha256::from_hex(&DIGEST.to_uppercase()).unwrap();
    assert_eq!(d.to_hex(), DIGEST);
    assert_eq!(d.short(), "2c26b46b68ff");
    for bad in ["", "2c26", &format!("{DIGEST}0"), &DIGEST.replace('2', "g")] {
        assert!(Sha256::from_hex(bad).is_err(), "{bad}");
    }
}

#[test]
fn requests_are_checked_before_downloading() {
    assert_eq!(
        request("https://cdimage.ubuntu.com/x.tar.gz").validate(),
        Ok(())
    );
    assert_eq!(request("http://127.0.0.1:8080/x").validate(), Ok(()));
    assert_eq!(request("http://localhost/x").validate(), Ok(()));
    for bad in [
        "http://example.com/x",
        "http://127.0.0.1.evil.com/x",
        "ftp://x/y",
        "https://",
        "https:///etc/passwd",
        "https://a b/c",
        "file:///etc/passwd",
    ] {
        assert!(
            matches!(request(bad).validate(), Err(InvalidRequest::Url(_))),
            "{bad}"
        );
    }
    let mut big = request("https://x/y");
    big.artifact.size = Some(3 << 30);
    assert!(matches!(
        big.validate(),
        Err(InvalidRequest::TooLarge { .. })
    ));
    let mut unnamed = request("https://x/y");
    unnamed.name = " ".into();
    assert_eq!(unnamed.validate(), Err(InvalidRequest::Name));
    for (name, ok) in [
        ("tool.bin", true),
        ("a/b", false),
        ("..", false),
        ("", false),
    ] {
        let mut file = request("https://x/y");
        file.artifact.format = ArchiveFormat::File { name: name.into() };
        assert_eq!(file.validate().is_ok(), ok, "{name}");
    }
    assert_eq!(request("https://x/y").download_limit(), 30 << 20);
}

fn path(raw: &str, strip: u32) -> Result<Option<String>, UnsafePath> {
    archive_path(raw, strip).map(|p| p.map(|p| p.as_str().to_owned()))
}

#[test]
fn archive_paths_stay_inside() {
    assert_eq!(path("usr/bin/env", 0), Ok(Some("usr/bin/env".into())));
    assert_eq!(path("./usr//bin/./env/", 0), Ok(Some("usr/bin/env".into())));
    assert_eq!(path("./", 0), Ok(None));
    assert_eq!(path("pkg-1.0/src/lib.rs", 1), Ok(Some("src/lib.rs".into())));
    assert_eq!(path("pkg-1.0/", 1), Ok(None));
    // A `:` is a normal character on Unix.
    assert_eq!(
        path("usr/share/man/man3/File::Spec.3pm.gz", 0),
        Ok(Some("usr/share/man/man3/File::Spec.3pm.gz".into()))
    );
    assert!(matches!(
        path("/etc/passwd", 0),
        Err(UnsafePath::Absolute(_))
    ));
    for climb in ["../x", "a/../../x", "a/..", "pkg/../x"] {
        assert!(
            matches!(path(climb, 1), Err(UnsafePath::ParentDir(_))),
            "{climb}"
        );
    }
    for odd in ["C:/Windows/x", "c:x", "a\\..\\..\\x", "a\0b"] {
        assert!(
            matches!(path(odd, 0), Err(UnsafePath::Character(_))),
            "{odd:?}"
        );
    }
    assert!(matches!(
        path(&"a/".repeat(3000), 0),
        Err(UnsafePath::TooLong(_))
    ));
}

#[test]
fn windows_refuses_devices_and_streams() {
    let p = |s: &str| archive_path(s, 0).unwrap().unwrap();
    assert!(windows_safe(&p("src/main.rs")).is_ok());
    for bad in [
        "a/CON",
        "aux.txt",
        "x/nul.tar.gz",
        "com1",
        "file.txt:stream",
        "trailing.",
        "space ",
        "q?",
    ] {
        assert!(windows_safe(&p(bad)).is_err(), "{bad}");
    }
}

fn downloading(received: u64, total: Option<u64>) -> Phase {
    Phase::Downloading {
        received,
        total,
        resumed_from: 0,
    }
}

#[test]
fn the_happy_path() {
    let mut p = Progress::new();
    for next in [
        downloading(0, Some(10)),
        downloading(4, Some(10)),
        downloading(10, Some(10)),
        Phase::Verifying,
        Phase::Extracting {
            entries: 0,
            bytes: 0,
        },
        Phase::Extracting {
            entries: 3,
            bytes: 99,
        },
        Phase::Committing,
        Phase::Installed,
    ] {
        p.apply(next.clone()).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(p.phase(), &next);
    }
    assert!(p.phase().is_finished());
    // Nothing after the end.
    assert!(p.apply(Phase::Queued).is_err());
    assert!(
        p.apply(Phase::Failed {
            step: Step::Commit,
            reason: "late".into(),
            rolled_back: true
        })
        .is_err()
    );
}

#[test]
fn steps_cannot_be_skipped_or_reversed() {
    let mut p = Progress::new();
    // No verification without a download, no install without verification.
    assert!(p.apply(Phase::Verifying).is_err());
    assert!(p.apply(Phase::Installed).is_err());
    p.apply(downloading(5, Some(10))).unwrap();
    // Not before the whole file arrived.
    assert!(p.apply(Phase::Verifying).is_err());
    assert!(
        p.apply(Phase::Extracting {
            entries: 0,
            bytes: 0
        })
        .is_err()
    );
    assert!(p.apply(downloading(4, Some(10))).is_err(), "backwards");
    assert!(p.apply(downloading(6, Some(11))).is_err(), "size changed");
    // The refused change left the phase alone.
    assert_eq!(p.phase(), &downloading(5, Some(10)));
    // A failure names the step it happened in.
    assert!(
        p.apply(Phase::Failed {
            step: Step::Extract,
            reason: "x".into(),
            rolled_back: true
        })
        .is_err()
    );
    p.apply(Phase::Cancelled {
        step: Step::Download,
    })
    .unwrap();
}

#[test]
fn a_download_starts_over_at_most_once() {
    let mut p = Progress::new();
    p.apply(downloading(5, Some(10))).unwrap();
    // The server ignored the resume request: from zero again.
    p.apply(downloading(0, Some(10))).unwrap();
    p.apply(downloading(10, Some(10))).unwrap();
    p.apply(Phase::Verifying).unwrap();
    // Already restarted once: a failed check now fails.
    assert!(p.apply(downloading(0, Some(10))).is_err());

    let mut q = Progress::new();
    q.apply(downloading(10, Some(10))).unwrap();
    q.apply(Phase::Verifying).unwrap();
    // A resumed file failed the check: fetch it all again, once.
    q.apply(downloading(0, Some(10))).unwrap();
    q.apply(downloading(10, Some(10))).unwrap();
    q.apply(Phase::Verifying).unwrap();
    assert!(q.apply(downloading(0, Some(10))).is_err());
}

fn record(id: &str, name: &str) -> EnvRecord {
    EnvRecord {
        id: EnvId::new(id).unwrap(),
        name: name.into(),
        version: "1".into(),
        path: format!("/data/envs/{id}"),
        url: "https://example.com/a.tar.gz".into(),
        sha256: Sha256::from_hex(DIGEST).unwrap(),
        download_bytes: 10,
        unpacked_bytes: 20,
        installed_at: Timestamp::from_unix_millis(1_796_556_795_042),
        tools_at: None,
    }
}

#[test]
fn the_registry_keeps_the_default_and_the_set_up_time() {
    let mut r = EnvRegistry::new();
    r.upsert(record("ubuntu-24-04", "Ubuntu"));
    let mut tooled = record("alpine", "Alpine");
    tooled.tools_at = Some(Timestamp::from_unix_millis(1_796_600_000_000));
    r.upsert(tooled);
    assert!(
        !r.set_default(Some(EnvId::new("missing").unwrap())),
        "only what is installed"
    );
    assert_eq!(r.default_id(), None);
    assert!(r.set_default(Some(EnvId::new("ubuntu-24-04").unwrap())));
    let bytes = r.encode();
    let text = String::from_utf8_lossy(&bytes);
    assert!(
        text.starts_with("pocketdev-env-registry 2\ndefault\tubuntu-24-04\n"),
        "{text}"
    );
    assert_eq!(EnvRegistry::decode(&bytes), Ok((r.clone(), 0)));

    // Removing the default leaves the device's own as the default.
    r.remove(&EnvId::new("ubuntu-24-04").unwrap());
    assert_eq!(r.default_id(), None);
    // A default line naming nothing installed is dropped and counted.
    let stale = format!("{}default\tgone\n", String::from_utf8_lossy(&r.encode()));
    let (back, skipped) = EnvRegistry::decode(stale.as_bytes()).unwrap();
    assert_eq!((back.default_id(), skipped), (None, 1));
}

#[test]
fn a_format_1_registry_is_still_read() {
    let v1 = "pocketdev-env-registry 1\n\
        ubuntu-24-04\tUbuntu\t24.04.5\t/data/envs/ubuntu-24-04\thttps://example.com/u.tar.gz\t\
        DIGEST\t10\t20\t1796556795042\n"
        .replace("DIGEST", DIGEST);
    let (r, skipped) = EnvRegistry::decode(v1.as_bytes()).unwrap();
    assert_eq!(skipped, 0);
    let record = r.get(&EnvId::new("ubuntu-24-04").unwrap()).unwrap();
    assert_eq!((record.unpacked_bytes, record.tools_at), (20, None));
    assert_eq!(r.default_id(), None);
}

#[test]
fn the_registry_round_trips_and_survives_damage() {
    let mut r = EnvRegistry::new();
    assert_eq!(r.upsert(record("node", "Node.js")), None);
    r.upsert(record("alpine", "Tabs\tand\nnewlines \\ too"));
    assert!(r.upsert(record("node", "Node.js 22")).is_some());
    assert_eq!(
        r.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(),
        ["alpine", "node"]
    );
    let bytes = r.encode();
    assert_eq!(EnvRegistry::decode(&bytes), Ok((r.clone(), 0)));

    let mut damaged = String::from_utf8(bytes).unwrap();
    damaged.push_str("Bad Id\tx\n");
    damaged.push_str("ok\tn\tv\tp\tu\tnot-a-digest\t1\t2\t3\n");
    let (back, skipped) = EnvRegistry::decode(damaged.as_bytes()).unwrap();
    assert_eq!((back.len(), skipped), (2, 2));

    assert_eq!(
        EnvRegistry::decode(b"pocketdev-env-registry 9\n"),
        Err(RegistryError::NewerFormat(9))
    );
    assert_eq!(EnvRegistry::decode(b"{}"), Err(RegistryError::NotARegistry));
    assert_eq!(
        r.remove(&EnvId::new("node").unwrap()).map(|e| e.name),
        Some("Node.js 22".into())
    );
    assert_eq!(r.len(), 1);
}

#[test]
fn requests_serialise_for_manifests() {
    let req = request("https://example.com/x.tar.gz");
    let json = serde_json::to_string(&req).unwrap();
    assert!(json.contains(DIGEST), "{json}");
    assert_eq!(serde_json::from_str::<InstallRequest>(&json).unwrap(), req);
    let evil = json.replace("ubuntu-24-04", "../etc");
    assert!(serde_json::from_str::<InstallRequest>(&evil).is_err());
}

#[test]
fn guest_files_are_checked() {
    let mut req = request("https://example.com/rootfs.tar.gz");
    req.files = vec![GuestFile::new("etc/resolv.conf", "nameserver 1.1.1.1\n")];
    req.validate().unwrap();
    for bad in ["", "/etc/passwd", "../x", "etc/../../x"] {
        req.files = vec![GuestFile::new(bad, "x")];
        assert!(
            matches!(req.validate(), Err(InvalidRequest::GuestFile(_))),
            "{bad:?}"
        );
    }
    req.files = vec![GuestFile::new("big", &"x".repeat(MAX_GUEST_FILE + 1))];
    assert!(matches!(req.validate(), Err(InvalidRequest::GuestFile(_))));
    req.files = vec![GuestFile {
        mode: 0o4755,
        ..GuestFile::new("suid", "x")
    }];
    assert!(matches!(req.validate(), Err(InvalidRequest::GuestFile(_))));
    req.files = vec![GuestFile::new("f", "x"); MAX_GUEST_FILES + 1];
    assert_eq!(req.validate(), Err(InvalidRequest::TooManyGuestFiles));
    // Older requests (the desktop's manifest hook) have no `files`.
    let json = serde_json::to_value(request("https://example.com/r.tar.gz")).unwrap();
    let mut obj = json.as_object().unwrap().clone();
    obj.remove("files");
    let back: InstallRequest = serde_json::from_value(obj.into()).unwrap();
    assert!(back.files.is_empty());
    let mode: GuestFile = serde_json::from_str(r#"{"path":"a","contents":"b"}"#).unwrap();
    assert_eq!(mode.mode, 0o644);
}
