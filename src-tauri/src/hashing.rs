//! Single-pass ED2K + CRC32 file hashing.

use std::fs::File;
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use md4::{Digest, Md4};
use serde::{Deserialize, Serialize};
use thiserror::Error;

pub const ED2K_CHUNK_SIZE: usize = 9_728_000;
const BUFFER_SIZE: usize = 1024 * 1024;
const PROGRESS_INTERVAL: Duration = Duration::from_millis(100);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileHashes {
    pub size: u64,
    /// Lowercase hex.
    pub ed2k: String,
    /// Lowercase hex, 8 chars.
    pub crc32: String,
}

#[derive(Debug, Error)]
pub enum HashError {
    #[error("failed to read {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("hashing was cancelled")]
    Cancelled,
    #[error("hashing task failed: {0}")]
    Task(String),
}

/// Cheap, clonable cancellation flag.
#[derive(Debug, Clone, Default)]
pub struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

/// Incremental ED2K + CRC32 hasher.
///
/// For data whose length is a non-zero exact multiple of the chunk size this produces the
/// "red" (old, AniDB-compatible) ED2K variant, exactly like legacy `Ed2k.cs` returns:
/// an extra MD4 of the empty string is appended to the chunk digest list before the final MD4
/// (this also applies when the data is exactly one chunk).
pub struct Hasher {
    chunk: Md4,
    chunk_filled: usize,
    chunk_digests: Vec<u8>,
    crc: crc32fast::Hasher,
    size: u64,
}

impl Default for Hasher {
    fn default() -> Self {
        Self::new()
    }
}

impl Hasher {
    pub fn new() -> Self {
        Self {
            chunk: Md4::new(),
            chunk_filled: 0,
            chunk_digests: Vec::new(),
            crc: crc32fast::Hasher::new(),
            size: 0,
        }
    }

    pub fn update(&mut self, mut data: &[u8]) {
        self.crc.update(data);
        self.size += data.len() as u64;
        while !data.is_empty() {
            let take = (ED2K_CHUNK_SIZE - self.chunk_filled).min(data.len());
            self.chunk.update(&data[..take]);
            self.chunk_filled += take;
            data = &data[take..];
            if self.chunk_filled == ED2K_CHUNK_SIZE {
                let digest = std::mem::take(&mut self.chunk).finalize();
                self.chunk_digests.extend_from_slice(&digest);
                self.chunk_filled = 0;
            }
        }
    }

    pub fn finish(self) -> FileHashes {
        let ed2k = if self.chunk_digests.is_empty() {
            // Less than one chunk (including empty input): plain MD4.
            self.chunk.finalize().to_vec()
        } else {
            let mut digests = self.chunk_digests;
            // A trailing partial chunk, or for exact multiples the MD4 of empty data ("red" variant).
            digests.extend_from_slice(&self.chunk.finalize());
            Md4::digest(&digests).to_vec()
        };
        FileHashes {
            size: self.size,
            ed2k: to_hex(&ed2k),
            crc32: format!("{:08x}", self.crc.finalize()),
        }
    }
}

fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Hashes a file synchronously. `progress(processed, total)` is called at most every 100 ms
/// or 1 % of the file, and once at the end.
pub fn hash_file_blocking(
    path: &Path,
    cancel: &CancelToken,
    mut progress: impl FnMut(u64, u64),
) -> Result<FileHashes, HashError> {
    let io_err = |source| HashError::Io {
        path: path.to_path_buf(),
        source,
    };
    let file = File::open(path).map_err(io_err)?;
    let total = file.metadata().map_err(io_err)?.len();
    let mut reader = BufReader::with_capacity(BUFFER_SIZE, file);
    let mut buf = vec![0u8; BUFFER_SIZE];
    let mut hasher = Hasher::new();

    let step = (total / 100).max(1);
    let mut last_bytes = 0u64;
    let mut last_time = Instant::now();
    progress(0, total);

    loop {
        if cancel.is_cancelled() {
            return Err(HashError::Cancelled);
        }
        let n = match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(io_err(e)),
        };
        hasher.update(&buf[..n]);
        let done = hasher.size;
        if done - last_bytes >= step || last_time.elapsed() >= PROGRESS_INTERVAL {
            progress(done, total);
            last_bytes = done;
            last_time = Instant::now();
        }
    }

    let hashes = hasher.finish();
    progress(hashes.size, hashes.size.max(total));
    Ok(hashes)
}

/// Hashes a file on the blocking thread pool.
pub async fn hash_file(
    path: PathBuf,
    cancel: CancelToken,
    progress: impl FnMut(u64, u64) + Send + 'static,
) -> Result<FileHashes, HashError> {
    tokio::task::spawn_blocking(move || hash_file_blocking(&path, &cancel, progress))
        .await
        .map_err(|e| HashError::Task(e.to_string()))?
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    fn hash_bytes(data: &[u8]) -> FileHashes {
        let mut h = Hasher::new();
        h.update(data);
        h.finish()
    }

    fn md4(data: &[u8]) -> Vec<u8> {
        Md4::digest(data).to_vec()
    }

    #[test]
    fn crc_vector() {
        assert_eq!(hash_bytes(b"123456789").crc32, "cbf43926");
        assert_eq!(hash_bytes(b"").crc32, "00000000");
    }

    #[test]
    fn small_inputs_are_plain_md4() {
        let empty = hash_bytes(b"");
        assert_eq!(empty.ed2k, "31d6cfe0d16ae931b73c59d7e0c089c0");
        assert_eq!(empty.size, 0);
        let abc = hash_bytes(b"abc");
        assert_eq!(abc.ed2k, "a448017aaf21d8525fc10ae87aa6729d");
        assert_eq!(abc.crc32, "352441c2");
    }

    #[test]
    fn exact_chunk_uses_red_variant() {
        let data = vec![0u8; ED2K_CHUNK_SIZE];
        let chunk = md4(&data);
        let mut cat = chunk.clone();
        cat.extend(md4(b""));
        let red = to_hex(&md4(&cat));
        let blue = to_hex(&chunk);
        let got = hash_bytes(&data);
        assert_eq!(got.ed2k, red);
        assert_ne!(got.ed2k, blue);
        assert_eq!(got.crc32, format!("{:08x}", crc32fast::hash(&data)));
    }

    #[test]
    fn chunk_plus_one() {
        let data = vec![0u8; ED2K_CHUNK_SIZE + 1];
        let mut cat = md4(&data[..ED2K_CHUNK_SIZE]);
        cat.extend(md4(&[0u8]));
        assert_eq!(hash_bytes(&data).ed2k, to_hex(&md4(&cat)));
    }

    #[test]
    fn split_updates_match_single_update() {
        let data: Vec<u8> = (0..ED2K_CHUNK_SIZE * 2 + 17)
            .map(|i| (i % 251) as u8)
            .collect();
        let mut h = Hasher::new();
        for part in data.chunks(777_777) {
            h.update(part);
        }
        assert_eq!(h.finish(), hash_bytes(&data));
    }

    #[tokio::test]
    async fn hash_file_reports_progress() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("f.bin");
        let data = vec![7u8; 3 * BUFFER_SIZE + 5];
        std::fs::write(&path, &data).expect("write");
        let calls = Arc::new(Mutex::new(Vec::new()));
        let c = calls.clone();
        let got = hash_file(path, CancelToken::new(), move |d, t| {
            c.lock().expect("lock").push((d, t))
        })
        .await
        .expect("hash");
        assert_eq!(got, hash_bytes(&data));
        let calls = calls.lock().expect("lock");
        let total = data.len() as u64;
        assert_eq!(calls.last(), Some(&(total, total)));
        assert!(calls.windows(2).all(|w| w[0].0 <= w[1].0));
    }

    #[tokio::test]
    async fn cancellation() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("f.bin");
        std::fs::write(&path, vec![0u8; 4 * BUFFER_SIZE]).expect("write");
        let cancel = CancelToken::new();
        let c = cancel.clone();
        let res = hash_file(path, cancel, move |done, _| {
            if done > 0 {
                c.cancel();
            }
        })
        .await;
        assert!(matches!(res, Err(HashError::Cancelled)));
    }

    #[tokio::test]
    async fn missing_file_is_io_error() {
        let res = hash_file(
            PathBuf::from("definitely/missing/file"),
            CancelToken::new(),
            |_, _| {},
        )
        .await;
        assert!(matches!(res, Err(HashError::Io { .. })));
    }
}
