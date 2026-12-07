//! JNI plumbing shared by the Keystore and the device bridge.

use jni::objects::JValueGen;
use jni::{JNIEnv, JavaVM};

pub(crate) type JResult<T> = Result<T, String>;

/// Turns a JNI error into a message, clearing a pending Java exception
/// (which would otherwise make every later JNI call fail).
pub(crate) fn describe(env: &mut JNIEnv<'_>, e: &jni::errors::Error) -> String {
    if env.exception_check().unwrap_or(false) {
        let throwable = env.exception_occurred().ok();
        let _ = env.exception_clear();
        if let Some(t) = throwable {
            let text = env
                .call_method(&t, "toString", "()Ljava/lang/String;", &[])
                .and_then(JValueGen::l)
                .ok()
                .and_then(|s| env.get_string(&s.into()).ok().map(String::from));
            let _ = env.exception_clear();
            if let Some(text) = text {
                return text;
            }
        }
    }
    e.to_string()
}

macro_rules! jtry {
    ($env:expr, $call:expr) => {
        match $call {
            Ok(v) => v,
            Err(e) => return Err($crate::jni_util::describe($env, &e)),
        }
    };
}

#[allow(unsafe_code)]
pub(crate) fn with_env<T>(f: impl FnOnce(&mut JNIEnv<'_>) -> JResult<T>) -> JResult<T> {
    let ctx = ndk_context::android_context();
    // SAFETY: `ndk-context` holds the process's JavaVM pointer, set by
    // android-activity before `android_main` and valid for the life of the
    // process. JavaVM is thread-safe by the JNI specification.
    let vm =
        unsafe { JavaVM::from_raw(ctx.vm().cast()) }.map_err(|e| format!("no Java VM: {e}"))?;
    // Attaches worker threads (detached again when the guard drops); a no-op
    // guard on threads Java already knows.
    let mut env = vm
        .attach_current_thread()
        .map_err(|e| format!("cannot attach to the Java VM: {e}"))?;
    // Local references are freed when the frame pops, even on attached
    // threads that live for the whole process.
    env.with_local_frame(32, |env| f(env).map_err(Msg))
        .map_err(|Msg(m)| m)
}

/// Error type for `with_local_frame`, which needs `From<jni::errors::Error>`
/// (raised if the frame itself cannot be pushed or popped).
struct Msg(String);

impl From<jni::errors::Error> for Msg {
    fn from(e: jni::errors::Error) -> Self {
        Self(format!("JNI local frame: {e}"))
    }
}
