#![allow(clippy::unwrap_used, clippy::panic)]

use super::*;

fn client(json: &str) -> Option<ClientMessage> {
    serde_json::from_str(json).ok()
}

#[test]
fn client_messages_on_the_wire() {
    assert_eq!(
        client(r#"{"type":"hello","version":1,"token":"abc"}"#),
        Some(ClientMessage::Hello {
            version: 1,
            token: "abc".into()
        })
    );
    assert_eq!(
        client(r#"{"type":"open_terminal","cols":80,"rows":24}"#),
        Some(ClientMessage::OpenTerminal(TerminalRequest {
            cols: 80,
            rows: 24,
            program: None,
            args: vec![]
        }))
    );
    assert_eq!(
        client(r#"{"type":"ack","bytes":65536}"#),
        Some(ClientMessage::Ack { bytes: 65536 })
    );
    assert_eq!(client(r#"{"type":"cancel"}"#), Some(ClientMessage::Cancel));
    let run =
        client(r#"{"type":"run","program":"ls","args":["-l"],"timeout_ms":1000,"max_output":10}"#)
            .unwrap();
    let ClientMessage::Run(r) = run else { panic!() };
    assert_eq!((r.program.as_str(), r.stdin_len), ("ls", None));
    // Round trip.
    let msg = ClientMessage::Resize { cols: 3, rows: 4 };
    assert_eq!(client(&serde_json::to_string(&msg).unwrap()), Some(msg));
}

#[test]
fn malformed_client_messages_are_refused() {
    for bad in [
        "",
        "{}",
        r#"{"type":"exec","cmd":"rm"}"#,
        r#"{"type":"hello","token":"x"}"#,
        r#"{"type":"hello","version":1,"token":"x","admin":true}"#,
        r#"{"type":"resize","cols":-1,"rows":2}"#,
        r#"{"type":"resize","cols":70000,"rows":2}"#,
        r#"{"type":"ack","bytes":-5}"#,
    ] {
        assert_eq!(client(bad), None, "{bad}");
    }
}

#[test]
fn server_messages_on_the_wire() {
    let w = ServerMessage::welcome(
        "bash".into(),
        Capabilities {
            terminals: true,
            commands: false,
        },
    );
    assert_eq!(
        serde_json::to_string(&w).unwrap(),
        r#"{"type":"welcome","version":1,"environment":"bash","terminals":true,"commands":false}"#
    );
    assert_eq!(
        serde_json::to_string(&ServerMessage::Exit { code: None }).unwrap(),
        r#"{"type":"exit","code":null}"#
    );
    assert_eq!(
        serde_json::to_string(&ServerMessage::error(ErrorKind::TimedOut, "slow")).unwrap(),
        r#"{"type":"error","kind":"timed_out","message":"slow"}"#
    );
}

#[test]
fn terminal_requests_are_checked() {
    let ok = TerminalRequest {
        cols: 80,
        rows: 24,
        program: Some("vim".into()),
        args: vec!["x".into()],
    };
    let spawn = ok.clone().into_spawn().unwrap();
    assert_eq!(
        (spawn.cols, spawn.rows, spawn.program.as_deref()),
        (80, 24, Some("vim"))
    );
    assert_eq!(TerminalRequest::from_spawn(&spawn), ok);
    for (cols, rows) in [(0, 24), (80, 0), (1001, 24)] {
        assert!(
            TerminalRequest {
                cols,
                rows,
                ..ok.clone()
            }
            .into_spawn()
            .is_err()
        );
    }
    let nul = TerminalRequest {
        args: vec!["a\0b".into()],
        ..ok.clone()
    };
    assert!(nul.into_spawn().is_err());
    let many = TerminalRequest {
        args: vec![String::new(); MAX_ARGS + 5],
        ..ok
    };
    assert!(many.into_spawn().is_err());
}

#[test]
fn run_requests_round_trip_and_are_capped() {
    let mut spec = CommandSpec::new("cargo", &["build"]);
    spec.stdin = Some(b"in".to_vec());
    spec.env = vec![("A".into(), "1".into())];
    spec.cwd = Some("/w".into());
    let req = RunRequest::from_spec(&spec);
    assert_eq!(req.validate(), Ok(Some(2)));
    assert_eq!(req.clone().into_spec(Some(b"in".to_vec())), spec);

    let huge = RunRequest {
        timeout_ms: u64::MAX,
        max_output: u64::MAX,
        ..req.clone()
    }
    .into_spec(None);
    assert_eq!(huge.timeout, MAX_RUN_TIMEOUT);
    assert_eq!(huge.max_output as u64, MAX_RUN_OUTPUT);

    for bad in [
        RunRequest {
            program: String::new(),
            ..req.clone()
        },
        RunRequest {
            stdin_len: Some(MAX_STDIN + 1),
            ..req.clone()
        },
        RunRequest {
            env: vec![("A=B".into(), "x".into())],
            ..req.clone()
        },
        RunRequest {
            env: vec![(String::new(), "x".into())],
            ..req.clone()
        },
        RunRequest {
            timeout_ms: 0,
            ..req.clone()
        },
        RunRequest {
            cwd: Some("a\0".into()),
            ..req
        },
    ] {
        assert!(bad.validate().is_err(), "{bad:?}");
    }
}

#[test]
fn errors_map_both_ways() {
    let t = Duration::from_secs(3);
    for e in [
        ExecError::Unsupported("u".into()),
        ExecError::Spawn("s".into()),
        ExecError::Cancelled,
        ExecError::TimedOut(t),
    ] {
        let kind = ErrorKind::from(&e);
        let back = exec_error(
            kind,
            match &e {
                ExecError::Unsupported(m) | ExecError::Spawn(m) => m.clone(),
                _ => String::new(),
            },
            t,
        );
        assert_eq!(back, e);
    }
    assert_eq!(
        exec_error(ErrorKind::Protocol, "bad".into(), t),
        ExecError::Environment("bad".into())
    );
}

#[test]
fn credit_stops_at_the_window_and_refuses_over_acks() {
    let mut c = Credit::default();
    assert!(c.may_send());
    c.sent(CHUNK);
    c.sent(usize::try_from(WINDOW).unwrap() - CHUNK);
    assert!(!c.may_send());
    c.acked(1).unwrap();
    assert!(c.may_send());
    assert!(c.acked(WINDOW).is_err());
    assert_eq!(c.in_flight(), WINDOW - 1, "a refused ack changes nothing");
}

#[test]
fn acks_are_batched() {
    let mut a = Acks::default();
    let step = usize::try_from(ACK_EVERY).unwrap() / 2 + 1;
    assert_eq!(a.delivered(step), None);
    assert_eq!(
        a.delivered(step),
        Some(ClientMessage::Ack {
            bytes: 2 * step as u64
        })
    );
    assert_eq!(a.delivered(1), None);
    // The client can never ack more than arrived, so the server's credit
    // returns to zero exactly.
    let mut credit = Credit::default();
    let mut acks = Acks::default();
    let mut acked = 0;
    for n in [100, CHUNK, CHUNK, CHUNK, 7, CHUNK] {
        credit.sent(n);
        if let Some(ClientMessage::Ack { bytes }) = acks.delivered(n) {
            credit.acked(bytes).unwrap();
            acked += bytes;
        }
    }
    assert_eq!(credit.in_flight() + acked, (100 + 4 * CHUNK + 7) as u64);
}

#[test]
fn output_is_split_into_tagged_frames() {
    let bytes = vec![9u8; CHUNK * 2 + 5];
    let frames: Vec<_> = output_frames(STDERR, &bytes).collect();
    assert_eq!(frames.len(), 3);
    assert!(frames.iter().all(|f| f[0] == STDERR));
    assert_eq!(
        frames.iter().map(|f| f.len() - 1).sum::<usize>(),
        bytes.len()
    );
    assert_eq!(output_frames(STDOUT, &[]).count(), 0);
}
