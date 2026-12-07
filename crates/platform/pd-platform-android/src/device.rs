//! The first-run permissions and the foreground service, through the app's
//! Java bridge (`platforms/android/app/src/main/java/studio/pocketdev`).
//!
//! The bridge's class is loaded with the activity's class loader: a thread
//! that Rust started only sees the system's classes through `FindClass`.
//! Kinds and states cross as ints in the order of the Rust enums
//! ([`PermissionKind::ALL`], [`PermissionState`]); `PocketDevBridge` keeps
//! the same order.

use jni::JNIEnv;
use jni::objects::{JClass, JIntArray, JObject, JValue, JValueGen};
use pd_ports::{
    BackgroundWork, DevicePermissions, PermissionKind, PermissionState, PermissionStatus,
    WorkNotice,
};

use crate::jni_util::{JResult, with_env};

const BRIDGE: &str = "studio.pocketdev.PocketDevBridge";

/// Android's permissions and foreground service. Construct it after
/// `android-activity` has initialised `ndk-context` (it has, by the time
/// `android_main` runs).
#[derive(Debug, Default, Clone, Copy)]
pub struct AndroidDevice;

/// The `NativeActivity` the app runs in.
#[allow(unsafe_code)]
fn activity<'l>() -> JObject<'l> {
    let ctx = ndk_context::android_context();
    // SAFETY: `ndk-context` holds a global reference to the activity, set by
    // android-activity before `android_main` and valid for the life of the
    // process. The local wrapper is never deleted (it does not own it).
    unsafe { JObject::from_raw(ctx.context().cast()) }
}

/// The bridge class, through the activity's class loader.
fn bridge<'l>(env: &mut JNIEnv<'l>, activity: &JObject<'_>) -> JResult<JClass<'l>> {
    let loader = jtry!(
        env,
        env.call_method(activity, "getClassLoader", "()Ljava/lang/ClassLoader;", &[])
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
        let activity = activity();
        let class = bridge(env, &activity)?;
        let arr = jtry!(
            env,
            env.call_static_method(
                &class,
                "permissionStates",
                "(Landroid/app/Activity;)[I",
                &[JValue::Object(&activity)],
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
        with_env(|env| {
            let activity = activity();
            let class = bridge(env, &activity)?;
            jtry!(
                env,
                env.call_static_method(
                    &class,
                    "requestPermission",
                    "(Landroid/app/Activity;I)V",
                    &[JValue::Object(&activity), JValue::Int(kind_code(kind))],
                )
            );
            Ok(())
        })
    }
}

impl BackgroundWork for AndroidDevice {
    fn set(&self, notice: Option<WorkNotice>) {
        let result = with_env(|env| {
            let activity = activity();
            let class = bridge(env, &activity)?;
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
                        JValue::Object(&activity),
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
