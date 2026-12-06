//! Android Keystore over JNI.
//!
//! Blob format (version 1): `1` ‖ IV length (1 byte) ‖ IV ‖ ciphertext‖tag.
//! The Keystore chooses the IV (keys are created with randomized encryption
//! required, so the app cannot pick one). The purpose is authenticated as
//! AAD, so a blob wrapped for one purpose does not unwrap for another.

use jni::objects::{JByteArray, JObject, JValue, JValueGen};
use jni::{JNIEnv, JavaVM};
use pd_ports::{VaultError, VaultInfo, VaultPort, VaultProtection};
use zeroize::Zeroizing;

const KEY_ALIAS: &str = "dev.pocketdev.studio.vault.v1";
const BLOB_V1: u8 = 1;
/// `Cipher.ENCRYPT_MODE` / `DECRYPT_MODE`.
const ENCRYPT_MODE: i32 = 1;
const DECRYPT_MODE: i32 = 2;
/// `KeyProperties.PURPOSE_ENCRYPT | PURPOSE_DECRYPT`.
const PURPOSE_ENCRYPT_DECRYPT: i32 = 1 | 2;
const GCM_TAG_BITS: i32 = 128;
const BUILDER: &str = "android/security/keystore/KeyGenParameterSpec$Builder";
const RET_BUILDER: &str = "Landroid/security/keystore/KeyGenParameterSpec$Builder;";

/// The Android Keystore. Construct it on Android after `android-activity`
/// has initialised `ndk-context` (it has, by the time `android_main` runs).
#[derive(Debug, Default, Clone, Copy)]
pub struct KeystoreVault;

type JResult<T> = Result<T, String>;

/// Turns a JNI error into a message, clearing a pending Java exception
/// (which would otherwise make every later JNI call fail).
fn describe(env: &mut JNIEnv<'_>, e: &jni::errors::Error) -> String {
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
            Err(e) => return Err(describe($env, &e)),
        }
    };
}

#[allow(unsafe_code)]
fn with_env<T>(f: impl FnOnce(&mut JNIEnv<'_>) -> JResult<T>) -> JResult<T> {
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

fn string_array<'l>(
    env: &mut JNIEnv<'l>,
    items: &[&str],
) -> Result<JObject<'l>, jni::errors::Error> {
    let len = i32::try_from(items.len()).unwrap_or(i32::MAX);
    let arr = env.new_object_array(len, "java/lang/String", JObject::null())?;
    for (i, s) in items.iter().enumerate() {
        let js = env.new_string(s)?;
        env.set_object_array_element(&arr, i32::try_from(i).unwrap_or(i32::MAX), js)?;
    }
    Ok(arr.into())
}

/// Loads the wrapping key, creating it in the Keystore on first use.
fn key<'l>(env: &mut JNIEnv<'l>) -> JResult<JObject<'l>> {
    let provider = jtry!(env, env.new_string("AndroidKeyStore"));
    let ks = jtry!(
        env,
        env.call_static_method(
            "java/security/KeyStore",
            "getInstance",
            "(Ljava/lang/String;)Ljava/security/KeyStore;",
            &[JValue::Object(&provider)],
        )
        .and_then(JValueGen::l)
    );
    jtry!(
        env,
        env.call_method(
            &ks,
            "load",
            "(Ljava/security/KeyStore$LoadStoreParameter;)V",
            &[JValue::Object(&JObject::null())]
        )
    );
    let alias = jtry!(env, env.new_string(KEY_ALIAS));
    let exists = jtry!(
        env,
        env.call_method(
            &ks,
            "containsAlias",
            "(Ljava/lang/String;)Z",
            &[JValue::Object(&alias)]
        )
        .and_then(JValueGen::z)
    );
    if exists {
        return Ok(jtry!(
            env,
            env.call_method(
                &ks,
                "getKey",
                "(Ljava/lang/String;[C)Ljava/security/Key;",
                &[JValue::Object(&alias), JValue::Object(&JObject::null())],
            )
            .and_then(JValueGen::l)
        ));
    }

    generate_key(env, &alias, &provider)
}

/// Creates the non-exportable AES-256 GCM key in the Keystore.
fn generate_key<'l>(
    env: &mut JNIEnv<'l>,
    alias: &JObject<'_>,
    provider: &JObject<'_>,
) -> JResult<JObject<'l>> {
    let aes = jtry!(env, env.new_string("AES"));
    let generator = jtry!(
        env,
        env.call_static_method(
            "javax/crypto/KeyGenerator",
            "getInstance",
            "(Ljava/lang/String;Ljava/lang/String;)Ljavax/crypto/KeyGenerator;",
            &[JValue::Object(&aes), JValue::Object(provider)],
        )
        .and_then(JValueGen::l)
    );
    let builder = jtry!(
        env,
        env.new_object(
            BUILDER,
            "(Ljava/lang/String;I)V",
            &[JValue::Object(alias), JValue::Int(PURPOSE_ENCRYPT_DECRYPT)]
        )
    );
    let modes = jtry!(env, string_array(env, &["GCM"]));
    jtry!(
        env,
        env.call_method(
            &builder,
            "setBlockModes",
            format!("([Ljava/lang/String;){RET_BUILDER}"),
            &[JValue::Object(&modes)]
        )
    );
    let paddings = jtry!(env, string_array(env, &["NoPadding"]));
    jtry!(
        env,
        env.call_method(
            &builder,
            "setEncryptionPaddings",
            format!("([Ljava/lang/String;){RET_BUILDER}"),
            &[JValue::Object(&paddings)],
        )
    );
    jtry!(
        env,
        env.call_method(
            &builder,
            "setKeySize",
            format!("(I){RET_BUILDER}"),
            &[JValue::Int(256)]
        )
    );
    let spec = jtry!(
        env,
        env.call_method(
            &builder,
            "build",
            "()Landroid/security/keystore/KeyGenParameterSpec;",
            &[]
        )
        .and_then(JValueGen::l)
    );
    jtry!(
        env,
        env.call_method(
            &generator,
            "init",
            "(Ljava/security/spec/AlgorithmParameterSpec;)V",
            &[JValue::Object(&spec)]
        )
    );
    Ok(jtry!(
        env,
        env.call_method(&generator, "generateKey", "()Ljavax/crypto/SecretKey;", &[])
            .and_then(JValueGen::l)
    ))
}

fn cipher<'l>(env: &mut JNIEnv<'l>) -> JResult<JObject<'l>> {
    let name = jtry!(env, env.new_string("AES/GCM/NoPadding"));
    Ok(jtry!(
        env,
        env.call_static_method(
            "javax/crypto/Cipher",
            "getInstance",
            "(Ljava/lang/String;)Ljavax/crypto/Cipher;",
            &[JValue::Object(&name)],
        )
        .and_then(JValueGen::l)
    ))
}

fn aad(purpose: &str) -> Vec<u8> {
    let mut a = b"pocketdev-vault-v1:".to_vec();
    a.extend_from_slice(purpose.as_bytes());
    a
}

/// Overwrites a Java byte array that held secret bytes.
fn wipe(env: &mut JNIEnv<'_>, arr: &JByteArray<'_>, len: usize) {
    let zeros = vec![0i8; len];
    let _ = env.set_byte_array_region(arr, 0, &zeros);
}

fn wrap_jni(env: &mut JNIEnv<'_>, purpose: &str, secret: &[u8]) -> JResult<Vec<u8>> {
    let key = key(env)?;
    let c = cipher(env)?;
    jtry!(
        env,
        env.call_method(
            &c,
            "init",
            "(ILjava/security/Key;)V",
            &[JValue::Int(ENCRYPT_MODE), JValue::Object(&key)]
        )
    );
    let aad_arr = jtry!(env, env.byte_array_from_slice(&aad(purpose)));
    jtry!(
        env,
        env.call_method(&c, "updateAAD", "([B)V", &[JValue::Object(&aad_arr)])
    );
    let input = jtry!(env, env.byte_array_from_slice(secret));
    let sealed = env
        .call_method(&c, "doFinal", "([B)[B", &[JValue::Object(&input)])
        .and_then(JValueGen::l);
    wipe(env, &input, secret.len());
    let sealed: JByteArray<'_> = jtry!(env, sealed).into();
    let iv: JByteArray<'_> = jtry!(
        env,
        env.call_method(&c, "getIV", "()[B", &[])
            .and_then(JValueGen::l)
    )
    .into();
    let iv = jtry!(env, env.convert_byte_array(&iv));
    let sealed = jtry!(env, env.convert_byte_array(&sealed));
    let iv_len = u8::try_from(iv.len()).map_err(|_| "IV too long".to_string())?;
    let mut blob = Vec::with_capacity(2 + iv.len() + sealed.len());
    blob.push(BLOB_V1);
    blob.push(iv_len);
    blob.extend_from_slice(&iv);
    blob.extend_from_slice(&sealed);
    Ok(blob)
}

fn unwrap_jni(env: &mut JNIEnv<'_>, purpose: &str, blob: &[u8]) -> JResult<Zeroizing<Vec<u8>>> {
    let (&version, rest) = blob.split_first().ok_or("empty blob")?;
    if version != BLOB_V1 {
        return Err(format!("unknown blob version {version}"));
    }
    let (&iv_len, rest) = rest.split_first().ok_or("truncated blob")?;
    if rest.len() <= usize::from(iv_len) {
        return Err("truncated blob".into());
    }
    let (iv, sealed) = rest.split_at(usize::from(iv_len));

    let key = key(env)?;
    let c = cipher(env)?;
    let iv_arr = jtry!(env, env.byte_array_from_slice(iv));
    let spec = jtry!(
        env,
        env.new_object(
            "javax/crypto/spec/GCMParameterSpec",
            "(I[B)V",
            &[JValue::Int(GCM_TAG_BITS), JValue::Object(&iv_arr)]
        )
    );
    jtry!(
        env,
        env.call_method(
            &c,
            "init",
            "(ILjava/security/Key;Ljava/security/spec/AlgorithmParameterSpec;)V",
            &[
                JValue::Int(DECRYPT_MODE),
                JValue::Object(&key),
                JValue::Object(&spec)
            ],
        )
    );
    let aad_arr = jtry!(env, env.byte_array_from_slice(&aad(purpose)));
    jtry!(
        env,
        env.call_method(&c, "updateAAD", "([B)V", &[JValue::Object(&aad_arr)])
    );
    let input = jtry!(env, env.byte_array_from_slice(sealed));
    let plain: JByteArray<'_> = jtry!(
        env,
        env.call_method(&c, "doFinal", "([B)[B", &[JValue::Object(&input)])
            .and_then(JValueGen::l)
    )
    .into();
    let out = Zeroizing::new(jtry!(env, env.convert_byte_array(&plain)));
    wipe(env, &plain, out.len());
    Ok(out)
}

impl VaultPort for KeystoreVault {
    fn info(&self) -> VaultInfo {
        VaultInfo {
            backend: "Android Keystore",
            protection: VaultProtection::OsKeyStore,
        }
    }

    fn wrap(&self, purpose: &str, secret: &[u8]) -> Result<Vec<u8>, VaultError> {
        with_env(|env| wrap_jni(env, purpose, secret)).map_err(VaultError::Backend)
    }

    fn unwrap(&self, purpose: &str, wrapped: &[u8]) -> Result<Zeroizing<Vec<u8>>, VaultError> {
        with_env(|env| unwrap_jni(env, purpose, wrapped)).map_err(VaultError::CannotUnwrap)
    }
}
