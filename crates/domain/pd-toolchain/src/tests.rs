#![allow(clippy::unwrap_used, clippy::panic, clippy::unnecessary_wraps)]

use super::*;

fn v(major: u32, minor: u32, patch: Option<u32>) -> Option<Version> {
    Some(Version {
        major,
        minor,
        patch,
    })
}

#[test]
fn versions_in_real_outputs() {
    for (text, want) in [
        ("git version 2.43.0", v(2, 43, Some(0))),
        ("v20.11.1", v(20, 11, Some(1))),
        ("Python 3.12.1", v(3, 12, Some(1))),
        ("rustc 1.95.0 (29483883e 2026-01-20)", v(1, 95, Some(0))),
        ("go version go1.22.1 linux/amd64", v(1, 22, Some(1))),
        ("openjdk version \"21.0.2\" 2024-01-16", v(21, 0, Some(2))),
        ("java version \"1.8.0_392\"", v(1, 8, Some(0))),
        ("gcc (Ubuntu 13.2.0-4ubuntu3) 13.2.0", v(13, 2, Some(0))),
        ("Ubuntu clang version 18.1.3 (1ubuntu1)", v(18, 1, Some(3))),
        ("GNU Make 4.3", v(4, 3, None)),
        (
            "cmake version 3.28.3\n\nCMake suite maintained…",
            v(3, 28, Some(3)),
        ),
        (
            "pip 24.0 from /usr/lib/python3/dist-packages/pip (python 3.12)",
            v(24, 0, None),
        ),
        ("10.2.4", v(10, 2, Some(4))),
    ] {
        assert_eq!(Version::parse(text), want, "{text}");
    }
}

#[test]
fn no_version_where_there_is_none() {
    for text in [
        "",
        "command not found",
        "built 2024-01-16",
        "release 7",
        "v.1",
        "1.",
    ] {
        assert_eq!(Version::parse(text), None, "{text}");
    }
}

#[test]
fn versions_order_and_display() {
    let a = Version::parse("1.9.0").unwrap();
    let b = Version::parse("1.10").unwrap();
    assert!(a < b);
    assert_eq!(a.to_string(), "1.9.0");
    assert_eq!(b.to_string(), "1.10");
}

#[test]
fn the_catalogue_is_well_formed() {
    let mut ids: Vec<_> = CATALOGUE.iter().map(|t| t.id).collect();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), CATALOGUE.len(), "ids are unique");
    assert!(CATALOGUE.iter().all(|t| !t.probes.is_empty()));
    assert_eq!(find("node").map(|t| t.name), Some("Node.js"));
    assert_eq!(find("nope"), None);
}

#[test]
fn interpreting_a_probe() {
    let java = find("java").unwrap();
    // On standard error, as java does.
    assert_eq!(
        java.interpret(
            "java",
            Some(0),
            b"",
            b"openjdk version \"21.0.2\" 2024-01-16\nOpenJDK Runtime"
        ),
        Detection::Found {
            program: "java".into(),
            version: v(21, 0, Some(2)),
            line: "openjdk version \"21.0.2\" 2024-01-16".into(),
        }
    );
    let py = find("python").unwrap();
    // The Windows Store's stand-in for Python exits with an error.
    assert_eq!(
        py.interpret(
            "python",
            Some(9009),
            b"",
            b"Python was not found; run without arguments"
        ),
        Detection::Failed(
            "python exited with code 9009: Python was not found; run without arguments".into()
        )
    );
    assert_eq!(
        py.interpret("python3", None, b"", b""),
        Detection::Failed("python3 was stopped by a signal".into())
    );
    // Long or odd output is shortened and cleaned.
    let long = format!("tool \x1b[1m{}", "x".repeat(300));
    let Detection::Found { line, version, .. } = py.interpret("p", Some(0), long.as_bytes(), b"")
    else {
        panic!()
    };
    assert_eq!(version, None);
    assert_eq!(line.chars().count(), MAX_LINE + 1);
    assert!(!line.contains('\x1b'));
}

#[test]
fn command_not_found_is_missing_not_failed() {
    let node = find("node").unwrap();
    // What `env` answers inside a PRoot guest for a program that is not there.
    assert_eq!(
        node.interpret(
            "node",
            Some(127),
            b"",
            b"/usr/bin/env: 'node': No such file or directory\n"
        ),
        Detection::Missing
    );
    // Any other failure is still reported.
    assert!(matches!(
        node.interpret("node", Some(1), b"", b"broken\n"),
        Detection::Failed(_)
    ));
}
