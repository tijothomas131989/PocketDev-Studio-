//! The first-run permissions and the foreground service, through the app's
//! Java bridge (`platforms/android/app/src/main/java/studio/pocketdev`).
//!
//! The bridge's class is loaded with the app's class loader: a thread
//! that Rust started only sees the system's classes through `FindClass`.
//! Kinds and states cross as ints in the order of the Rust enums
//! ([`PermissionKind::ALL`], [`PermissionState`]); `PocketDevBridge` keeps
//! the same order.

use jni::JNIEnv;
use jni::objects::{GlobalRef, JClass, JIntArray, JObject, JString, JValue, JValueGen};
use pd_ports::{
    BackgroundWork, DevicePermissions, PermissionKind, PermissionState, PermissionStatus,
    TerminalDevice, WorkNotice,
};

use crate::jni_util::{JResult, with_env};

const BRIDGE: &str = "studio.pocketdev.PocketDevBridge";

/// Android's permissions and foreground service. Construct it with
/// [`AndroidDevice::new`] from the `NativeActivity` that `android_main`
/// receives.
///
/// Two objects are involved. `ndk-context`'s context is the
/// `Application`: it reads states and runs the service. The activity is
/// needed for the system's permission dialog.
#[derive(Debug, Clone)]
pub struct AndroidDevice {
    /// The `NativeActivity`, held by a JNI global reference.
    activity: Option<GlobalRef>,
}

impl AndroidDevice {
    /// `activity` is `AndroidApp::activity_as_ptr()`: a `jobject` for the
    /// `NativeActivity`. A null pointer leaves requests without a dialog
    /// (they report an error).
    #[must_use]
    #[allow(unsafe_code)]
    pub fn new(activity: *mut std::ffi::c_void) -> Self {
        let activity = (!activity.is_null())
            .then(|| {
                with_env(|env| {
                    // SAFETY: `activity_as_ptr` is the NativeActivity glue's
                    // global reference to the activity, valid while
                    // `android_main` runs; a new global reference of our own
                    // keeps it valid for as long as this value lives.
                    let local = unsafe { JObject::from_raw(activity.cast()) };
                    Ok(jtry!(env, env.new_global_ref(&local)))
                })
                .map_err(|e| tracing::warn!(target: "pd::android", "the activity: {e}"))
                .ok()
            })
            .flatten();
        Self { activity }
    }

    /// Sends the app to the background (Back on Home), keeping its work
    /// running.
    pub fn move_to_back(&self) {
        let Some(activity) = &self.activity else {
            return;
        };
        let result = with_env(|env| {
            let class = bridge(env, &context())?;
            jtry!(
                env,
                env.call_static_method(
                    &class,
                    "moveToBack",
                    "(Landroid/app/Activity;)V",
                    &[JValue::Object(activity.as_obj())],
                )
            );
            Ok(())
        });
        if let Err(e) = result {
            tracing::warn!(target: "pd::android", "cannot go to the background: {e}");
        }
    }
}

fn activity_call(
    device: &AndroidDevice,
    what: &str,
    call: impl FnOnce(&mut JNIEnv<'_>, &JClass<'_>, &JObject<'_>) -> JResult<()>,
) -> Result<(), String> {
    let activity = device
        .activity
        .as_ref()
        .ok_or_else(|| "no activity".to_owned())?;
    with_env(|env| {
        let class = bridge(env, &context())?;
        call(env, &class, activity.as_obj())
    })
    .map_err(|e| {
        tracing::warn!(target: "pd::android", "{what}: {e}");
        e.clone()
    })
}

impl TerminalDevice for AndroidDevice {
    fn haptic(&self) {
        let _ = activity_call(self, "haptic feedback", |env, class, activity| {
            jtry!(
                env,
                env.call_static_method(
                    class,
                    "haptic",
                    "(Landroid/app/Activity;)V",
                    &[JValue::Object(activity)]
                )
            );
            Ok(())
        });
    }

    fn keep_screen_on(&self, on: bool) {
        let _ = activity_call(self, "keeping the screen on", |env, class, activity| {
            jtry!(
                env,
                env.call_static_method(
                    class,
                    "keepScreenOn",
                    "(Landroid/app/Activity;Z)V",
                    &[JValue::Object(activity), JValue::Bool(u8::from(on))],
                )
            );
            Ok(())
        });
    }

    fn pick_file(&self, into: &str) -> Result<(), String> {
        activity_call(self, "the file picker", |env, class, activity| {
            let dir = jtry!(env, env.new_string(into));
            jtry!(
                env,
                env.call_static_method(
                    class,
                    "pickFile",
                    "(Landroid/app/Activity;Ljava/lang/String;)V",
                    &[JValue::Object(activity), JValue::Object(&dir)],
                )
            );
            Ok(())
        })
    }
}

/// Logs why the app's last process ended, when it crashed, stopped
/// answering or failed to start (Android 11+): a crash on a phone then
/// shows in Diagnostics, Logs.
pub fn log_last_exit() {
    let result = with_env(|env| {
        let context = context();
        let class = bridge(env, &context)?;
        let text = jtry!(
            env,
            env.call_static_method(
                &class,
                "lastExit",
                "(Landroid/content/Context;)Ljava/lang/String;",
                &[JValue::Object(&context)],
            )
            .and_then(JValueGen::l)
        );
        let text = JString::from(text);
        let text = jtry!(env, env.get_string(&text));
        Ok(String::from(text))
    });
    match result {
        Ok(text) if !text.is_empty() => {
            tracing::warn!(target: "pd::android", "the app's last run ended: {text}");
        }
        Ok(_) => {}
        Err(e) => tracing::warn!(target: "pd::android", "cannot read the last exit: {e}"),
    }
}

/// The app's `Context` from `ndk-context` (the `Application`).
#[allow(unsafe_code)]
fn context<'l>() -> JObject<'l> {
    let ctx = ndk_context::android_context();
    // SAFETY: `ndk-context` holds a global reference to the app's context,
    // set by android-activity before `android_main` and valid for the life
    // of the process. The local wrapper is never deleted (it does not own
    // it).
    unsafe { JObject::from_raw(ctx.context().cast()) }
}

/// The bridge class, through the app's class loader.
fn bridge<'l>(env: &mut JNIEnv<'l>, context: &JObject<'_>) -> JResult<JClass<'l>> {
    let loader = jtry!(
        env,
        env.call_method(context, "getClassLoader", "()Ljava/lang/ClassLoader;", &[])
            .and_then(JValueGen::l)
    );
    let name = jtry!(env, env.new_string(BRIDGE));
    let class = jtry!(
        env,
        env.call_method(
            &loader,
            "loadClass",
            "(Ljava/lang/String;)Ljava/lang/Class;",
            &[JValue::Object(&name)],
        )
        .and_then(JValueGen::l)
    );
    Ok(JClass::from(class))
}

fn state(code: i32) -> PermissionState {
    match code {
        0 => PermissionState::Granted,
        1 => PermissionState::Denied,
        2 => PermissionState::NotNeeded,
        _ => PermissionState::Unknown,
    }
}

fn kind_code(kind: PermissionKind) -> i32 {
    PermissionKind::ALL
        .iter()
        .position(|&k| k == kind)
        .and_then(|i| i32::try_from(i).ok())
        .unwrap_or(-1)
}

fn read_states() -> JResult<Vec<i32>> {
    with_env(|env| {
        let context = context();
        let class = bridge(env, &context)?;
        let arr = jtry!(
            env,
            env.call_static_method(
                &class,
                "permissionStates",
                "(Landroid/content/Context;)[I",
                &[JValue::Object(&context)],
            )
            .and_then(JValueGen::l)
        );
        let arr = JIntArray::from(arr);
        let len = jtry!(env, env.get_array_length(&arr));
        let mut out = vec![0; usize::try_from(len).unwrap_or(0)];
        jtry!(env, env.get_int_array_region(&arr, 0, &mut out));
        Ok(out)
    })
}

impl DevicePermissions for AndroidDevice {
    fn statuses(&self) -> Vec<PermissionStatus> {
        let codes = read_states().unwrap_or_else(|e| {
            tracing::warn!(target: "pd::android", "cannot read permissions: {e}");
            Vec::new()
        });
        PermissionKind::ALL
            .iter()
            .enumerate()
            .map(|(i, &kind)| PermissionStatus {
                kind,
                state: codes.get(i).map_or(PermissionState::Unknown, |&c| state(c)),
            })
            .collect()
    }

    fn request(&self, kind: PermissionKind) -> Result<(), String> {
        let Some(activity) = &self.activity else {
            return Err("the app has no activity to ask from".to_owned());
        };
        with_env(|env| {
            let class = bridge(env, &context())?;
            jtry!(
                env,
                env.call_static_method(
                    &class,
                    "requestPermission",
                    "(Landroid/app/Activity;I)V",
                    &[
                        JValue::Object(activity.as_obj()),
                        JValue::Int(kind_code(kind))
                    ],
                )
            );
            Ok(())
        })
    }
}

impl BackgroundWork for AndroidDevice {
    fn set(&self, notice: Option<WorkNotice>) {
        let result = with_env(|env| {
            let context = context();
            let class = bridge(env, &context)?;
            let (active, title, text, permille, transfer) = match &notice {
                Some(n) => (
                    true,
                    n.title.as_str(),
                    n.text.as_str(),
                    n.progress.map_or(-1, i32::from),
                    n.transfer,
                ),
                None => (false, "", "", -1, false),
            };
            let title = jtry!(env, env.new_string(title));
            let text = jtry!(env, env.new_string(text));
            jtry!(
                env,
                env.call_static_method(
                    &class,
                    "setWork",
                    "(Landroid/content/Context;ZLjava/lang/String;Ljava/lang/String;IZ)V",
                    &[
                        JValue::Object(&context),
                        JValue::Bool(u8::from(active)),
                        JValue::Object(&title),
                        JValue::Object(&text),
                        JValue::Int(permille),
                        JValue::Bool(u8::from(transfer)),
                    ],
                )
            );
            Ok(())
        });
        if let Err(e) = result {
            tracing::warn!(target: "pd::android", "foreground service: {e}");
        }
    }
}
