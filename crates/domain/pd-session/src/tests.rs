use super::*;

fn env(name: &str) -> EnvironmentRef {
    EnvironmentRef {
        key: "local".into(),
        kind: EnvironmentKind::Local,
        name: name.into(),
    }
}

fn id(n: u128) -> SessionId {
    SessionId::from_u128(n)
}

const T0: Timestamp = Timestamp::from_unix_millis(1_000);

fn opened(n: u128) -> Sessions {
    let mut s = Sessions::new();
    for i in 1..=n {
        s.open(id(i), env("bash"), T0).unwrap();
    }
    s
}

#[test]
fn opening_numbers_titles_and_brings_to_front() {
    let s = opened(3);
    let titles: Vec<_> = s.list().iter().map(|i| i.title.as_str()).collect();
    assert_eq!(titles, ["bash 1", "bash 2", "bash 3"]);
    assert_eq!(s.active().unwrap().id, id(3));
    assert!(s.list().iter().all(|i| i.state == SessionState::Starting));
    // An environment without a usable name.
    let mut s = Sessions::new();
    s.open(id(1), env("\u{1b}\u{7}"), T0).unwrap();
    assert_eq!(s.list()[0].title, "Session 1");
}

#[test]
fn at_most_max_sessions() {
    let mut s = opened(MAX_SESSIONS as u128);
    assert!(!s.can_open());
    assert_eq!(
        s.open(id(99), env("bash"), T0).unwrap_err(),
        SessionError::TooMany
    );
    s.close(id(1)).unwrap();
    assert!(s.can_open());
    // Numbers keep counting: titles are never reused while open.
    assert_eq!(s.open(id(99), env("bash"), T0).unwrap().title, "bash 9");
}

#[test]
fn lifecycle_rules() {
    use SessionState::{Closed, Exited, Failed, Running, Starting};
    let ok = [
        (Starting, Running),
        (Starting, Failed("x".into())),
        (Running, Exited(Some(0))),
        (Running, Exited(None)),
        (Running, Failed("x".into())),
        (Exited(Some(1)), Starting),
        (Failed("x".into()), Starting),
        (Running, Closed),
        (Starting, Closed),
    ];
    for (from, to) in &ok {
        assert!(from.can_transition_to(to), "{from} -> {to}");
    }
    let bad = [
        (Starting, Exited(Some(0))),
        (Running, Starting),
        (Running, Running),
        (Exited(None), Running),
        (Closed, Starting),
        (Closed, Closed),
    ];
    for (from, to) in &bad {
        assert!(!from.can_transition_to(to), "{from} -> {to}");
    }
    assert!(Starting.is_live() && Running.is_live() && !Exited(None).is_live());
}

#[test]
fn transitions_are_checked() {
    let mut s = opened(1);
    s.transition(id(1), SessionState::Running).unwrap();
    s.transition(id(1), SessionState::Exited(Some(0))).unwrap();
    let err = s.transition(id(1), SessionState::Running).unwrap_err();
    assert_eq!(
        err.to_string(),
        "a session cannot go from ended with code 0 to running"
    );
    s.transition(id(1), SessionState::Starting).unwrap();
    // Closing goes through close().
    assert!(matches!(
        s.transition(id(1), SessionState::Closed),
        Err(SessionError::IllegalTransition { .. })
    ));
    assert_eq!(
        s.transition(id(7), SessionState::Running),
        Err(SessionError::NotFound)
    );
}

#[test]
fn closing_brings_a_neighbour_to_front() {
    let mut s = opened(4);
    s.activate(id(2)).unwrap();
    let closed = s.close(id(2)).unwrap();
    assert_eq!(closed.state, SessionState::Closed);
    assert_eq!(s.active().unwrap().id, id(3), "the one to the right");
    s.activate(id(4)).unwrap();
    s.close(id(4)).unwrap();
    assert_eq!(
        s.active().unwrap().id,
        id(3),
        "the last: the one to the left"
    );
    // Closing a session in the background keeps the front one.
    s.close(id(1)).unwrap();
    assert_eq!(s.active().unwrap().id, id(3));
    s.close(id(3)).unwrap();
    assert!(s.active().is_none() && s.is_empty());
    assert_eq!(s.close(id(3)), Err(SessionError::NotFound));
    assert_eq!(s.activate(id(3)), Err(SessionError::NotFound));
}

#[test]
fn titles_are_cleaned() {
    assert_eq!(clean_title("  vim main.rs \n"), "vim main.rs");
    assert_eq!(clean_title("a\u{1b}]0;evil\u{7}b"), "a]0;evilb");
    assert_eq!(clean_title(&"x".repeat(200)).chars().count(), MAX_TITLE);
    assert_eq!(clean_title("\t\r\n"), "");
    let mut s = opened(1);
    assert!(s.rename(id(1), "build").unwrap());
    assert!(!s.rename(id(1), "build").unwrap(), "unchanged");
    assert!(
        !s.rename(id(1), "\u{7}").unwrap(),
        "empty keeps the old title"
    );
    assert_eq!(s.get(id(1)).unwrap().title, "build");
}

#[test]
fn states_serialise_with_a_tag() {
    let json = serde_json::to_string(&SessionState::Exited(Some(2))).unwrap();
    assert_eq!(json, r#"{"state":"exited","detail":2}"#);
    let back: SessionState = serde_json::from_str(&json).unwrap();
    assert_eq!(back, SessionState::Exited(Some(2)));
}

#[test]
fn a_running_session_pauses_and_resumes_and_can_end_while_paused() {
    use SessionState::{Exited, Paused, Running, Starting};
    assert!(Running.can_transition_to(&Paused));
    assert!(Paused.can_transition_to(&Running));
    assert!(Paused.can_transition_to(&Exited(None)));
    assert!(!Starting.can_transition_to(&Paused));
    assert!(Paused.is_live());
    assert_eq!(Paused.to_string(), "paused");
}
