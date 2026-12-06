//! Encrypted key-value store over IndexedDB and WebCrypto.
//!
//! Record value format (version 1): `1` ‖ IV (12 bytes) ‖ ciphertext‖tag.

use js_sys::{Array, Uint8Array};
use pd_ports::{BoxFuture, HealthProbe, KeyValueStore, ProbeReport, StorageError};
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;
use web_sys::{Crypto, CryptoKey, IdbDatabase, IdbTransactionMode};

use crate::idb::{self, KEY_STORE, KV_STORE, js_err, object};

const DATA_KEY_ID: &str = "data-key-v1";
const RECORD_V1: u8 = 1;
const IV_LEN: usize = 12;
const TAG_LEN: usize = 16;

/// The browser's encrypted key-value store. Holds no JavaScript objects (it
/// opens IndexedDB per operation), so it is `Send + Sync` like the native
/// stores and can sit behind the same port.
#[derive(Debug, Default, Clone, Copy)]
pub struct WebStore;

fn unavailable(e: impl Into<String>) -> StorageError {
    StorageError::Unavailable(e.into())
}

fn backend(e: &JsValue) -> StorageError {
    StorageError::Backend(js_err(e))
}

fn record_key(namespace: &str, key: &str) -> JsValue {
    // U+001F (unit separator) cannot appear in our namespaces.
    JsValue::from_str(&format!("{namespace}\u{1f}{key}"))
}

fn aad(namespace: &str, key: &str) -> Vec<u8> {
    let mut a = b"pocketdev-web-kv-v1\0".to_vec();
    a.extend_from_slice(namespace.as_bytes());
    a.push(0);
    a.extend_from_slice(key.as_bytes());
    a
}

async fn get_raw(db: &IdbDatabase, store: &str, key: &JsValue) -> Result<JsValue, StorageError> {
    let tx = db
        .transaction_with_str_and_mode(store, IdbTransactionMode::Readonly)
        .map_err(|e| backend(&e))?;
    let req = tx
        .object_store(store)
        .map_err(|e| backend(&e))?
        .get(key)
        .map_err(|e| backend(&e))?;
    idb::request(&req).await.map_err(|e| backend(&e))
}

/// The data key, created on first use with `extractable: false`.
async fn data_key(db: &IdbDatabase) -> Result<CryptoKey, StorageError> {
    let id = JsValue::from_str(DATA_KEY_ID);
    if let Ok(key) = get_raw(db, KEY_STORE, &id).await?.dyn_into::<CryptoKey>() {
        return Ok(key);
    }
    let crypto: Crypto = idb::global("crypto").map_err(unavailable)?;
    let algorithm = object(&[("name", &"AES-GCM".into()), ("length", &256.into())]);
    let usages = Array::of2(&"encrypt".into(), &"decrypt".into());
    let created = crypto
        .subtle()
        .generate_key_with_object(&algorithm, false, &usages)
        .map_err(|e| unavailable(js_err(&e)))?;
    let key: CryptoKey = JsFuture::from(created)
        .await
        .map_err(|e| unavailable(js_err(&e)))?
        .dyn_into()
        .map_err(|_| unavailable("WebCrypto returned no key"))?;
    if key.extractable() {
        return Err(unavailable("the browser created an extractable key"));
    }

    // `add`, not `put`: if another tab stored a key first, keep theirs.
    let tx = db
        .transaction_with_str_and_mode(KEY_STORE, IdbTransactionMode::Readwrite)
        .map_err(|e| backend(&e))?;
    let done = idb::committed(&tx);
    let req = tx
        .object_store(KEY_STORE)
        .map_err(|e| backend(&e))?
        .add_with_key(&key, &id)
        .map_err(|e| backend(&e))?;
    if idb::request(&req).await.is_ok() && done.await.is_ok() {
        return Ok(key);
    }
    get_raw(db, KEY_STORE, &id)
        .await?
        .dyn_into::<CryptoKey>()
        .map_err(|_| unavailable("cannot store the data key"))
}

async fn seal(key: &CryptoKey, aad: &[u8], plaintext: &[u8]) -> Result<Vec<u8>, StorageError> {
    let crypto: Crypto = idb::global("crypto").map_err(unavailable)?;
    let mut iv = [0u8; IV_LEN];
    crypto
        .get_random_values_with_u8_array(&mut iv)
        .map_err(|e| backend(&e))?;
    let params = object(&[
        ("name", &"AES-GCM".into()),
        ("iv", &Uint8Array::from(&iv[..]).into()),
        ("additionalData", &Uint8Array::from(aad).into()),
        ("tagLength", &128.into()),
    ]);
    let promise = crypto
        .subtle()
        .encrypt_with_object_and_u8_array(&params, key, plaintext)
        .map_err(|e| backend(&e))?;
    let sealed = Uint8Array::new(&JsFuture::from(promise).await.map_err(|e| backend(&e))?).to_vec();
    let mut record = Vec::with_capacity(1 + IV_LEN + sealed.len());
    record.push(RECORD_V1);
    record.extend_from_slice(&iv);
    record.extend_from_slice(&sealed);
    Ok(record)
}

async fn open_record(key: &CryptoKey, aad: &[u8], record: &[u8]) -> Result<Vec<u8>, StorageError> {
    let corrupt = |why: &str| StorageError::Corrupt(why.to_owned());
    let (&version, rest) = record
        .split_first()
        .ok_or_else(|| corrupt("empty record"))?;
    if version != RECORD_V1 {
        return Err(corrupt("unknown record version"));
    }
    if rest.len() < IV_LEN + TAG_LEN {
        return Err(corrupt("truncated record"));
    }
    let (iv, sealed) = rest.split_at(IV_LEN);
    let crypto: Crypto = idb::global("crypto").map_err(unavailable)?;
    let params = object(&[
        ("name", &"AES-GCM".into()),
        ("iv", &Uint8Array::from(iv).into()),
        ("additionalData", &Uint8Array::from(aad).into()),
        ("tagLength", &128.into()),
    ]);
    let promise = crypto
        .subtle()
        .decrypt_with_object_and_u8_array(&params, key, sealed)
        .map_err(|e| backend(&e))?;
    let plain = JsFuture::from(promise)
        .await
        .map_err(|_| corrupt("authentication failed: the record was altered or moved"))?;
    Ok(Uint8Array::new(&plain).to_vec())
}

impl WebStore {
    async fn get_value(namespace: &str, key: &str) -> Result<Option<Vec<u8>>, StorageError> {
        let db = idb::open().await.map_err(unavailable)?;
        let raw = get_raw(&db, KV_STORE, &record_key(namespace, key)).await?;
        if raw.is_undefined() {
            db.close();
            return Ok(None);
        }
        let record = raw
            .dyn_into::<Uint8Array>()
            .map_err(|_| StorageError::Corrupt("record is not bytes".into()))?
            .to_vec();
        let data_key = data_key(&db).await?;
        let value = open_record(&data_key, &aad(namespace, key), &record).await;
        db.close();
        value.map(Some)
    }

    async fn write(namespace: &str, key: &str, value: Option<&[u8]>) -> Result<(), StorageError> {
        let db = idb::open().await.map_err(unavailable)?;
        let record = match value {
            Some(v) => Some(seal(&data_key(&db).await?, &aad(namespace, key), v).await?),
            None => None,
        };
        let tx = db
            .transaction_with_str_and_mode(KV_STORE, IdbTransactionMode::Readwrite)
            .map_err(|e| backend(&e))?;
        let done = idb::committed(&tx);
        let store = tx.object_store(KV_STORE).map_err(|e| backend(&e))?;
        let id = record_key(namespace, key);
        let req = match &record {
            Some(r) => store.put_with_key(&Uint8Array::from(&r[..]), &id),
            None => store.delete(&id),
        }
        .map_err(|e| backend(&e))?;
        idb::request(&req).await.map_err(|e| backend(&e))?;
        // Durable only once the transaction commits.
        let committed = done.await.map_err(|e| backend(&e));
        db.close();
        committed.map(drop)
    }

    /// The stored record exactly as IndexedDB holds it (for the probe).
    async fn raw_record(namespace: &str, key: &str) -> Result<Vec<u8>, StorageError> {
        let db = idb::open().await.map_err(unavailable)?;
        let raw = get_raw(&db, KV_STORE, &record_key(namespace, key)).await;
        db.close();
        Ok(raw?
            .dyn_into::<Uint8Array>()
            .map(|a| a.to_vec())
            .unwrap_or_default())
    }
}

impl KeyValueStore for WebStore {
    fn get<'a>(
        &'a self,
        namespace: &'a str,
        key: &'a str,
    ) -> BoxFuture<'a, Result<Option<Vec<u8>>, StorageError>> {
        Box::pin(Self::get_value(namespace, key))
    }

    fn put<'a>(
        &'a self,
        namespace: &'a str,
        key: &'a str,
        value: Vec<u8>,
    ) -> BoxFuture<'a, Result<(), StorageError>> {
        Box::pin(async move { Self::write(namespace, key, Some(&value)).await })
    }

    fn delete<'a>(
        &'a self,
        namespace: &'a str,
        key: &'a str,
    ) -> BoxFuture<'a, Result<(), StorageError>> {
        Box::pin(Self::write(namespace, key, None))
    }
}

/// "Encrypted storage" on the web: a full write, inspect, read, delete
/// cycle against the real IndexedDB with the real non-extractable key.
#[derive(Debug, Default, Clone, Copy)]
pub struct WebStorageProbe;

const PROBE_NS: &str = "diagnostics";
const PROBE_KEY: &str = "storage-probe";

async fn probe_cycle() -> Result<(), String> {
    let store = WebStore;
    let marker = format!("pocketdev-probe-{}", js_sys::Date::now());
    store
        .put(PROBE_NS, PROBE_KEY, marker.clone().into_bytes())
        .await
        .map_err(|e| e.to_string())?;
    let raw = WebStore::raw_record(PROBE_NS, PROBE_KEY)
        .await
        .map_err(|e| e.to_string())?;
    if raw.len() != 1 + IV_LEN + marker.len() + TAG_LEN {
        return Err(format!("unexpected record size {}", raw.len()));
    }
    if raw.windows(marker.len()).any(|w| w == marker.as_bytes()) {
        return Err("the value is stored in plain text".into());
    }
    let back = store
        .get(PROBE_NS, PROBE_KEY)
        .await
        .map_err(|e| e.to_string())?;
    if back.as_deref() != Some(marker.as_bytes()) {
        return Err("read-back differs from what was written".into());
    }
    store
        .delete(PROBE_NS, PROBE_KEY)
        .await
        .map_err(|e| e.to_string())?;
    if store
        .get(PROBE_NS, PROBE_KEY)
        .await
        .map_err(|e| e.to_string())?
        .is_some()
    {
        return Err("delete did not remove the value".into());
    }
    Ok(())
}

impl HealthProbe for WebStorageProbe {
    fn name(&self) -> &'static str {
        "Encrypted storage"
    }

    fn run(&self) -> BoxFuture<'_, ProbeReport> {
        Box::pin(async {
            match probe_cycle().await {
                Ok(()) => ProbeReport {
                    passed: true,
                    detail: "IndexedDB, AES-256-GCM (WebCrypto, non-extractable key): \
                             encrypted write, read and delete OK"
                        .to_owned(),
                },
                Err(e) => ProbeReport {
                    passed: false,
                    detail: format!("{e}; settings will not be saved"),
                },
            }
        })
    }
}
