use std::collections::HashMap;
use std::sync::Mutex;

use thiserror::Error;

pub const KEYRING_SERVICE: &str = "net.autosorter.app";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SecretKey {
    AnidbPassword,
    MalToken,
}

impl SecretKey {
    pub fn as_str(self) -> &'static str {
        match self {
            SecretKey::AnidbPassword => "anidb_password",
            SecretKey::MalToken => "mal_token",
        }
    }
}

/// Error messages never contain secret values.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum SecretError {
    /// No usable credential store on this system; credentials won't be remembered.
    #[error("secure credential storage is unavailable: {0}")]
    Unavailable(String),
    #[error("credential storage error: {0}")]
    Backend(String),
}

pub trait SecretStore: Send + Sync {
    fn get(&self, key: SecretKey) -> Result<Option<String>, SecretError>;
    fn set(&self, key: SecretKey, value: &str) -> Result<(), SecretError>;
    /// Deleting a missing secret is not an error.
    fn delete(&self, key: SecretKey) -> Result<(), SecretError>;
}

#[derive(Debug, Clone)]
pub struct KeyringSecretStore {
    service: String,
}

impl Default for KeyringSecretStore {
    fn default() -> Self {
        Self {
            service: KEYRING_SERVICE.to_string(),
        }
    }
}

impl KeyringSecretStore {
    fn entry(&self, name: &str) -> Result<keyring::Entry, SecretError> {
        keyring::Entry::new(&self.service, name).map_err(map_keyring_error)
    }
}

fn map_keyring_error(error: keyring::Error) -> SecretError {
    match error {
        keyring::Error::NoStorageAccess(e) | keyring::Error::PlatformFailure(e) => {
            tracing::warn!(error = %e, "platform credential store unavailable");
            SecretError::Unavailable(e.to_string())
        }
        // BadEncoding carries raw secret bytes; never format it.
        keyring::Error::BadEncoding(_) => {
            SecretError::Backend("stored credential is not valid UTF-8".to_string())
        }
        other => SecretError::Backend(other.to_string()),
    }
}

impl RawEntryStore for KeyringSecretStore {
    fn get_raw(&self, name: &str) -> Result<Option<String>, SecretError> {
        match self.entry(name)?.get_password() {
            Ok(value) => Ok(Some(value)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(map_keyring_error(e)),
        }
    }

    fn set_raw(&self, name: &str, value: &str) -> Result<(), SecretError> {
        self.entry(name)?
            .set_password(value)
            .map_err(map_keyring_error)
    }

    fn delete_raw(&self, name: &str) -> Result<(), SecretError> {
        match self.entry(name)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(map_keyring_error(e)),
        }
    }
}

impl SecretStore for KeyringSecretStore {
    fn get(&self, key: SecretKey) -> Result<Option<String>, SecretError> {
        chunked_get(self, key.as_str())
    }

    fn set(&self, key: SecretKey, value: &str) -> Result<(), SecretError> {
        chunked_set(self, key.as_str(), value)
    }

    fn delete(&self, key: SecretKey) -> Result<(), SecretError> {
        chunked_delete(self, key.as_str())
    }
}

/// Per-entry credential backend whose entries may be size-limited (Windows Credential
/// Manager caps blobs at 2560 bytes, i.e. ~1280 UTF-16 chars).
pub trait RawEntryStore: Send + Sync {
    fn get_raw(&self, name: &str) -> Result<Option<String>, SecretError>;
    fn set_raw(&self, name: &str, value: &str) -> Result<(), SecretError>;
    /// Deleting a missing entry is not an error.
    fn delete_raw(&self, name: &str) -> Result<(), SecretError>;
}

/// [`SecretStore`] that splits long values across several entries of a [`RawEntryStore`].
pub struct ChunkedSecretStore<R: RawEntryStore> {
    raw: R,
}

impl<R: RawEntryStore> ChunkedSecretStore<R> {
    pub fn new(raw: R) -> Self {
        Self { raw }
    }
}

impl<R: RawEntryStore> SecretStore for ChunkedSecretStore<R> {
    fn get(&self, key: SecretKey) -> Result<Option<String>, SecretError> {
        chunked_get(&self.raw, key.as_str())
    }

    fn set(&self, key: SecretKey, value: &str) -> Result<(), SecretError> {
        chunked_set(&self.raw, key.as_str(), value)
    }

    fn delete(&self, key: SecretKey) -> Result<(), SecretError> {
        chunked_delete(&self.raw, key.as_str())
    }
}

// Chunking scheme:
// - Values of at most `CHUNK_CHARS` chars that don't start with `CHUNK_MAGIC` are stored
//   verbatim in the base entry `<name>` (also how legacy values were written).
// - Otherwise the value is split on char boundaries into N pieces of ≤ `CHUNK_CHARS` chars.
//   Pieces 2..=N go to `<name>.1` .. `<name>.{N-1}`; the base entry holds
//   `CHUNK_MAGIC` + "N:LEN:" + piece 1, where LEN is the total char count.
// The magic starts with U+0001, which can't come from a typed password or JSON token, and
// values starting with it are always written in chunked form, so the scheme is
// unambiguous for anything written by this code. A legacy value that somehow matched the
// header would fail the count/length checks and read as an error (never as other data).
const CHUNK_MAGIC: &str = "\u{1}asc1:";
const CHUNK_CHARS: usize = 1000;
const MAX_CHUNKS: usize = 64;

fn piece_name(name: &str, index: usize) -> String {
    format!("{name}.{index}")
}

fn corrupt() -> SecretError {
    SecretError::Backend("stored credential is incomplete or corrupt".to_string())
}

fn split_chars(value: &str, size: usize) -> Vec<&str> {
    let mut pieces = Vec::new();
    let mut rest = value;
    while !rest.is_empty() {
        let end = rest.char_indices().nth(size).map_or(rest.len(), |(i, _)| i);
        let (head, tail) = rest.split_at(end);
        pieces.push(head);
        rest = tail;
    }
    pieces
}

fn chunked_get(raw: &dyn RawEntryStore, name: &str) -> Result<Option<String>, SecretError> {
    let Some(base) = raw.get_raw(name)? else {
        return Ok(None);
    };
    let Some(header) = base.strip_prefix(CHUNK_MAGIC) else {
        return Ok(Some(base));
    };
    let mut parts = header.splitn(3, ':');
    let count: usize = parts
        .next()
        .and_then(|s| s.parse().ok())
        .ok_or_else(corrupt)?;
    let len: usize = parts
        .next()
        .and_then(|s| s.parse().ok())
        .ok_or_else(corrupt)?;
    let first = parts.next().ok_or_else(corrupt)?;
    if count == 0 || count > MAX_CHUNKS {
        return Err(corrupt());
    }
    let mut value = first.to_string();
    for i in 1..count {
        match raw.get_raw(&piece_name(name, i))? {
            Some(piece) => value.push_str(&piece),
            None => return Err(corrupt()),
        }
    }
    if value.chars().count() != len {
        return Err(corrupt());
    }
    Ok(Some(value))
}

fn chunked_set(raw: &dyn RawEntryStore, name: &str, value: &str) -> Result<(), SecretError> {
    let pieces = split_chars(value, CHUNK_CHARS);
    if pieces.len() <= 1 && !value.starts_with(CHUNK_MAGIC) {
        raw.set_raw(name, value)?;
        return delete_pieces_from(raw, name, 1);
    }
    if pieces.len() > MAX_CHUNKS {
        return Err(SecretError::Backend(
            "credential is too large to store".into(),
        ));
    }
    // Pieces first, base last, so the base header never points at pieces not yet written.
    for (i, piece) in pieces.iter().enumerate().skip(1) {
        raw.set_raw(&piece_name(name, i), piece)?;
    }
    let len = value.chars().count();
    let first = pieces.first().copied().unwrap_or("");
    raw.set_raw(
        name,
        &format!("{CHUNK_MAGIC}{}:{len}:{first}", pieces.len()),
    )?;
    delete_pieces_from(raw, name, pieces.len().max(1))
}

fn chunked_delete(raw: &dyn RawEntryStore, name: &str) -> Result<(), SecretError> {
    raw.delete_raw(name)?;
    delete_pieces_from(raw, name, 1)
}

/// Pieces are always written contiguously, so stop at the first missing one.
fn delete_pieces_from(
    raw: &dyn RawEntryStore,
    name: &str,
    start: usize,
) -> Result<(), SecretError> {
    for i in start..MAX_CHUNKS {
        let piece = piece_name(name, i);
        if raw.get_raw(&piece)?.is_none() {
            break;
        }
        raw.delete_raw(&piece)?;
    }
    Ok(())
}

/// Test backend that rejects entries over `limit` chars, like Windows Credential Manager.
#[cfg(test)]
#[derive(Default)]
pub(crate) struct LimitedRawStore {
    pub(crate) entries: Mutex<HashMap<String, String>>,
    pub(crate) limit: usize,
}

#[cfg(test)]
impl LimitedRawStore {
    pub(crate) fn new(limit: usize) -> Self {
        Self {
            entries: Mutex::default(),
            limit,
        }
    }
}

#[cfg(test)]
impl RawEntryStore for LimitedRawStore {
    fn get_raw(&self, name: &str) -> Result<Option<String>, SecretError> {
        Ok(self.entries.lock().unwrap().get(name).cloned())
    }

    fn set_raw(&self, name: &str, value: &str) -> Result<(), SecretError> {
        if value.chars().count() > self.limit {
            return Err(SecretError::Backend("value too large".into()));
        }
        self.entries
            .lock()
            .unwrap()
            .insert(name.to_string(), value.to_string());
        Ok(())
    }

    fn delete_raw(&self, name: &str) -> Result<(), SecretError> {
        self.entries.lock().unwrap().remove(name);
        Ok(())
    }
}

#[derive(Default)]
pub struct InMemorySecretStore {
    values: Mutex<HashMap<SecretKey, String>>,
    unavailable: bool,
}

impl InMemorySecretStore {
    /// A store whose every operation fails with [`SecretError::Unavailable`].
    pub fn unavailable() -> Self {
        Self {
            values: Mutex::default(),
            unavailable: true,
        }
    }

    fn with_values<T>(
        &self,
        f: impl FnOnce(&mut HashMap<SecretKey, String>) -> T,
    ) -> Result<T, SecretError> {
        if self.unavailable {
            return Err(SecretError::Unavailable("in-memory store disabled".into()));
        }
        let mut guard = self
            .values
            .lock()
            .map_err(|_| SecretError::Backend("secret store lock poisoned".into()))?;
        Ok(f(&mut guard))
    }
}

impl SecretStore for InMemorySecretStore {
    fn get(&self, key: SecretKey) -> Result<Option<String>, SecretError> {
        self.with_values(|v| v.get(&key).cloned())
    }

    fn set(&self, key: SecretKey, value: &str) -> Result<(), SecretError> {
        self.with_values(|v| {
            v.insert(key, value.to_string());
        })
    }

    fn delete(&self, key: SecretKey) -> Result<(), SecretError> {
        self.with_values(|v| {
            v.remove(&key);
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_names() {
        assert_eq!(SecretKey::AnidbPassword.as_str(), "anidb_password");
        assert_eq!(SecretKey::MalToken.as_str(), "mal_token");
    }

    #[test]
    fn in_memory_roundtrip() {
        let store = InMemorySecretStore::default();
        assert_eq!(store.get(SecretKey::MalToken), Ok(None));
        store.set(SecretKey::MalToken, "tok").expect("set");
        assert_eq!(store.get(SecretKey::MalToken), Ok(Some("tok".into())));
        assert_eq!(store.get(SecretKey::AnidbPassword), Ok(None));
        store.delete(SecretKey::MalToken).expect("delete");
        store.delete(SecretKey::MalToken).expect("delete missing");
        assert_eq!(store.get(SecretKey::MalToken), Ok(None));
    }

    #[test]
    fn unavailable_store_reports_distinct_error() {
        let store = InMemorySecretStore::unavailable();
        assert!(matches!(
            store.set(SecretKey::AnidbPassword, "x"),
            Err(SecretError::Unavailable(_))
        ));
        assert!(matches!(
            store.get(SecretKey::AnidbPassword),
            Err(SecretError::Unavailable(_))
        ));
    }

    #[test]
    fn keyring_errors_are_mapped() {
        let e = map_keyring_error(keyring::Error::NoStorageAccess("no dbus".into()));
        assert!(matches!(e, SecretError::Unavailable(_)));
        let e = map_keyring_error(keyring::Error::BadEncoding(b"hunter2\xff".to_vec()));
        assert!(!e.to_string().contains("hunter2"));
    }

    const LIMIT: usize = 1280;

    fn chunked() -> ChunkedSecretStore<LimitedRawStore> {
        ChunkedSecretStore::new(LimitedRawStore::new(LIMIT))
    }

    fn entry_names(store: &ChunkedSecretStore<LimitedRawStore>) -> Vec<String> {
        let mut names: Vec<_> = store.raw.entries.lock().unwrap().keys().cloned().collect();
        names.sort();
        names
    }

    fn long_value(chars: usize) -> String {
        // Mix in multi-byte chars to exercise char-boundary splitting.
        "aé€𝄞".chars().cycle().take(chars).collect()
    }

    #[test]
    fn chunked_roundtrip_4kb() {
        let store = chunked();
        let value = long_value(4096);
        store.set(SecretKey::MalToken, &value).expect("set");
        assert_eq!(store.get(SecretKey::MalToken), Ok(Some(value)));
        assert_eq!(
            entry_names(&store),
            vec![
                "mal_token",
                "mal_token.1",
                "mal_token.2",
                "mal_token.3",
                "mal_token.4"
            ]
        );
    }

    #[test]
    fn shrinking_value_removes_extra_pieces() {
        let store = chunked();
        store.set(SecretKey::MalToken, &long_value(4096)).unwrap();
        let shorter = long_value(1500);
        store.set(SecretKey::MalToken, &shorter).unwrap();
        assert_eq!(store.get(SecretKey::MalToken), Ok(Some(shorter)));
        assert_eq!(entry_names(&store), vec!["mal_token", "mal_token.1"]);
        store.set(SecretKey::MalToken, "short").unwrap();
        assert_eq!(store.get(SecretKey::MalToken), Ok(Some("short".into())));
        assert_eq!(entry_names(&store), vec!["mal_token"]);
    }

    #[test]
    fn delete_removes_all_pieces() {
        let store = chunked();
        store.set(SecretKey::MalToken, &long_value(4096)).unwrap();
        store.set(SecretKey::AnidbPassword, "pw").unwrap();
        store.delete(SecretKey::MalToken).unwrap();
        store.delete(SecretKey::MalToken).expect("delete missing");
        assert_eq!(store.get(SecretKey::MalToken), Ok(None));
        assert_eq!(entry_names(&store), vec!["anidb_password"]);
    }

    #[test]
    fn missing_piece_is_error_without_secret() {
        let store = chunked();
        let value = long_value(4096);
        store.set(SecretKey::MalToken, &value).unwrap();
        store.raw.delete_raw("mal_token.2").unwrap();
        let err = store.get(SecretKey::MalToken).unwrap_err();
        let prefix: String = value.chars().take(20).collect();
        assert!(!err.to_string().contains(&prefix));
    }

    #[test]
    fn legacy_single_value_reads_unchanged() {
        let store = chunked();
        store
            .raw
            .set_raw("anidb_password", "chunks:3:hunter2")
            .unwrap();
        assert_eq!(
            store.get(SecretKey::AnidbPassword),
            Ok(Some("chunks:3:hunter2".into()))
        );
    }

    #[test]
    fn header_lookalike_values_roundtrip() {
        let store = chunked();
        let tricky = format!("{CHUNK_MAGIC}2:5:x");
        store.set(SecretKey::AnidbPassword, &tricky).unwrap();
        assert_eq!(store.get(SecretKey::AnidbPassword), Ok(Some(tricky)));
        // A raw base that looks like a header but is inconsistent is an error, not data.
        store
            .raw
            .set_raw("mal_token", &format!("{CHUNK_MAGIC}1:99:x"))
            .unwrap();
        assert!(store.get(SecretKey::MalToken).is_err());
    }

    #[test]
    fn short_values_use_single_entry() {
        let store = chunked();
        let value = long_value(CHUNK_CHARS);
        store.set(SecretKey::MalToken, &value).unwrap();
        assert_eq!(entry_names(&store), vec!["mal_token"]);
        assert_eq!(store.raw.get_raw("mal_token"), Ok(Some(value)));
    }

    #[test]
    fn keyring_store_is_object_safe() {
        let _store: Box<dyn SecretStore> = Box::new(KeyringSecretStore::default());
    }
}
