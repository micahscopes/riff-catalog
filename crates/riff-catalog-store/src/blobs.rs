//! The blob directory: bytes addressed by their digest, under
//! `blobs/<algorithm>/<hex>` in the corpus directory.
//!
//! A blob is written beside its final name and renamed into place, so a reader
//! sees the whole file or none of it, and two writers of the same bytes cannot
//! corrupt each other: each writes a temporary file of its own and the renames
//! put identical content at one name. Reading recomputes the digest, so a file
//! whose bytes do not hash to its name is an error, never an absence.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use anyhow::{Context, Result, bail};
use riff_catalog_claims::ContentAlgorithm;
use riff_catalog_core::{Digest, blake3_content_digest};

/// Distinguishes the temporary files of one process; the process id
/// distinguishes processes.
static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// How many temporary names to try before giving up (a stale file of a crashed
/// writer with the same process id can occupy one).
const TEMP_ATTEMPTS: usize = 16;

/// The digest of `bytes` under `algorithm`, with no header.
pub fn content_digest(algorithm: ContentAlgorithm, bytes: &[u8]) -> Digest {
    match algorithm {
        ContentAlgorithm::Blake3 => blake3_content_digest(bytes),
        ContentAlgorithm::Sha256 => {
            use sha2::{Digest as _, Sha256};
            Digest::from_bytes(Sha256::digest(bytes).into())
        }
    }
}

/// Where the blob with this digest lives under the corpus directory `dir`.
pub fn blob_path(dir: &Path, algorithm: ContentAlgorithm, digest: &Digest) -> PathBuf {
    dir.join("blobs")
        .join(algorithm.as_str())
        .join(digest.to_hex())
}

/// Whether the file at `path` exists and holds exactly `bytes`.
fn holds_exactly(path: &Path, bytes: &[u8]) -> Result<bool> {
    match std::fs::read(path) {
        Ok(found) => Ok(found == bytes),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error).with_context(|| format!("reading {}", path.display())),
    }
}

/// Create a fresh temporary file in `parent`, named for `hex`.
fn create_temp(parent: &Path, hex: &str) -> Result<(PathBuf, std::fs::File)> {
    for _ in 0..TEMP_ATTEMPTS {
        let number = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = parent.join(format!(".{hex}.{}.{number}.tmp", std::process::id()));
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(file) => return Ok((path, file)),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => {
                return Err(error).with_context(|| format!("creating {}", path.display()));
            }
        }
    }
    bail!("no free temporary name for blob {hex} in {}", parent.display())
}

/// Write `bytes` to `path` through a temporary file in the same directory, so
/// that a reader sees the whole file or none of it. A file already at `path` is
/// replaced. `hex` names the temporary file. The directory is created.
pub(crate) fn write_atomic(path: &Path, hex: &str, bytes: &[u8]) -> Result<()> {
    let parent = path.parent().expect("a stored path has a parent");
    std::fs::create_dir_all(parent)
        .with_context(|| format!("creating dir {}", parent.display()))?;
    let (temp, mut file) = create_temp(parent, hex)?;
    let written = file
        .write_all(bytes)
        .and_then(|()| file.sync_all())
        .with_context(|| format!("writing {}", temp.display()));
    drop(file);
    // The rename is the commit point; until it, the file is absent.
    let committed = written.and_then(|()| {
        std::fs::rename(&temp, path).with_context(|| format!("storing {}", path.display()))
    });
    if let Err(error) = committed {
        // Another writer may have stored the same bytes in the meantime.
        let stored = holds_exactly(path, bytes).unwrap_or(false);
        let _ = std::fs::remove_file(&temp);
        if stored {
            return Ok(());
        }
        return Err(error);
    }
    Ok(())
}

/// Store `bytes` and return their digest. A blob already stored with these
/// bytes is left as it is; one stored under this name with other bytes (a
/// damaged file) is replaced.
pub fn put_blob(dir: &Path, algorithm: ContentAlgorithm, bytes: &[u8]) -> Result<Digest> {
    let digest = content_digest(algorithm, bytes);
    let path = blob_path(dir, algorithm, &digest);
    if !holds_exactly(&path, bytes)? {
        write_atomic(&path, &digest.to_hex(), bytes)?;
    }
    Ok(digest)
}

/// The bytes stored under `digest`, or `None` when no such blob is stored. A
/// file that cannot be read, or whose bytes do not hash to its name, is an
/// error.
pub fn get_blob(
    dir: &Path,
    algorithm: ContentAlgorithm,
    digest: &Digest,
) -> Result<Option<Vec<u8>>> {
    let path = blob_path(dir, algorithm, digest);
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error).with_context(|| format!("reading {}", path.display())),
    };
    let found = content_digest(algorithm, &bytes);
    if found != *digest {
        bail!(
            "blob {} is damaged: its bytes hash to {} under {}",
            path.display(),
            found,
            algorithm.as_str()
        );
    }
    Ok(Some(bytes))
}
