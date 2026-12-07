#![allow(clippy::unwrap_used, clippy::panic, clippy::unnecessary_wraps)]

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use pd_ports::{
    Capabilities, CommandOutput, PtyError, PtyOutput, PtySession, SpawnRequest, storage::BoxFuture,
};
use pd_session::{EnvironmentKind, EnvironmentRef};
use pd_toolchain::Version;

use super::*;

fn block_on<F: Future>(f: F) -> F::Output {
    let mut cx = Context::from_waker(std::task::Waker::noop());
    let mut f = std::pin::pin!(f);
    loop {
        if let Poll::Ready(v) = f.as_mut().poll(&mut cx) {
            return v;
        }
    }
}

/// Answers each program from a table; anything else does not exist.
#[derive(Default)]
struct Fake {
    answers: HashMap<&'static str, Result<CommandOutput, ExecError>>,
    asked: Mutex<Vec<String>>,
}

fn ok(code: i32, stdout: &str) -> Result<CommandOutput, ExecError> {
    Ok(CommandOutput {
        code: Some(code),
        stdout: stdout.as_bytes().to_vec(),
        stderr: Vec::new(),
        truncated: false,
        elapsed: Duration::ZERO,
    })
}

impl ExecutionEnvironment for Fake {
    fn describe(&self) -> EnvironmentRef {
        EnvironmentRef {
            key: "fake".into(),
            kind: EnvironmentKind::Local,
            name: "fake".into(),
        }
    }
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            terminals: false,
            commands: true,
        }
    }
    fn open_terminal(
        &self,
        _: SpawnRequest,
        _: Arc<dyn PtyOutput>,
    ) -> Result<Box<dyn PtySession>, PtyError> {
        Err(PtyError::Unsupported("fake".into()))
    }
    fn run(
        &self,
        spec: CommandSpec,
        _: CancellationToken,
    ) -> BoxFuture<'static, Result<CommandOutput, ExecError>> {
        assert_eq!(spec.timeout, PROBE_TIMEOUT);
        assert_eq!(spec.max_output, PROBE_OUTPUT);
        self.asked.lock().unwrap().push(spec.program.clone());
        let answer = self
            .answers
            .get(spec.program.as_str())
            .cloned()
            .unwrap_or_else(|| Err(ExecError::Spawn(format!("{}: not found", spec.program))));
        Box::pin(std::future::ready(answer))
    }
}

fn status<'a>(all: &'a [ToolchainStatus], id: &str) -> &'a Detection {
    &all.iter().find(|t| t.id == id).unwrap().detection
}

#[test]
fn found_missing_and_failed() {
    let mut fake = Fake::default();
    fake.answers.insert("git", ok(0, "git version 2.43.0\n"));
    // `python3` is absent; `python` is the Windows stand-in; `py` works.
    fake.answers.insert("python", ok(9009, ""));
    fake.answers.insert("py", ok(0, "Python 3.12.1\n"));
    fake.answers
        .insert("node", Err(ExecError::TimedOut(PROBE_TIMEOUT)));
    fake.answers.insert("make", ok(2, ""));
    let all = block_on(scan(&fake, &CancellationToken::new())).unwrap();

    assert_eq!(all.len(), CATALOGUE.len());
    assert_eq!(
        all.iter().map(|t| t.id).collect::<Vec<_>>(),
        CATALOGUE.iter().map(|t| t.id).collect::<Vec<_>>(),
        "catalogue order"
    );
    assert!(matches!(
        status(&all, "git"),
        Detection::Found {
            version: Some(Version {
                major: 2,
                minor: 43,
                ..
            }),
            ..
        }
    ));
    assert!(matches!(status(&all, "python"), Detection::Found { program, .. } if program == "py"));
    assert_eq!(
        status(&all, "node"),
        &Detection::Failed("node did not answer within 10 s".into())
    );
    assert_eq!(
        status(&all, "make"),
        &Detection::Failed("make exited with code 2".into())
    );
    assert_eq!(status(&all, "go"), &Detection::Missing);
    // Every candidate of a missing toolchain was tried; none after a find.
    let asked = fake.asked.lock().unwrap();
    assert!(asked.iter().any(|p| p == "npm.cmd"));
    assert_eq!(asked.iter().filter(|p| p.starts_with("py")).count(), 3);
}

#[test]
fn a_failing_environment_stops_the_scan() {
    let mut fake = Fake::default();
    fake.answers.insert(
        "git",
        Err(ExecError::Environment(
            "the gateway connection closed".into(),
        )),
    );
    let err = block_on(scan(&fake, &CancellationToken::new())).unwrap_err();
    assert!(err.contains("gateway connection closed"), "{err}");
    // It stopped after the first group.
    assert!(fake.asked.lock().unwrap().len() <= 2 * PARALLEL + 2);
}
