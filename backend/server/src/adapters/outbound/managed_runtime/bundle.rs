use std::{
    fs,
    path::{Path, PathBuf},
};

use sha2::{Digest, Sha256};

use super::{ManagedRuntimePin, WORKER};
use crate::adapters::outbound::runtime_files::{err, hash_file, hex_digest};

pub(super) fn verify_bundle_manifest(bundle: &Path, pin: &ManagedRuntimePin) -> Result<(), String> {
    let (total, digest) = bundle_measure(bundle, pin.bundle_bytes)?;
    if total != pin.bundle_bytes || digest != pin.bundle_manifest_sha256.to_ascii_lowercase() {
        return Err("Runtime bundle does not match release manifest".into());
    }
    Ok(())
}
pub(super) fn bundle_measure(bundle: &Path, maximum: u64) -> Result<(u64, String), String> {
    use std::os::unix::ffi::OsStrExt;
    fn collect(
        root: &Path,
        dir: &Path,
        entries: &mut Vec<PathBuf>,
        depth: usize,
    ) -> Result<(), String> {
        if depth > 64 {
            return Err("Runtime bundle directory depth exceeds limit".into());
        }
        for entry in fs::read_dir(dir).map_err(err)? {
            let entry = entry.map_err(err)?;
            let path = entry.path();
            if entries.len() >= 10_000 {
                return Err("Runtime bundle entry count exceeds limit".into());
            }
            entries.push(path.strip_prefix(root).map_err(err)?.to_path_buf());
            if entry.file_type().map_err(err)?.is_dir() {
                collect(root, &path, entries, depth + 1)?;
            }
        }
        Ok(())
    }
    let mut entries = Vec::new();
    collect(bundle, bundle, &mut entries, 0)?;
    entries.sort_by(|a, b| a.as_os_str().as_bytes().cmp(b.as_os_str().as_bytes()));
    let mut digest = Sha256::new();
    let mut total = 0u64;
    for relative in entries {
        let path = bundle.join(&relative);
        let meta = fs::symlink_metadata(&path).map_err(err)?;
        let name = hex_digest(relative.as_os_str().as_bytes());
        let record = if meta.is_dir() {
            format!("D {name}\n")
        } else if meta.file_type().is_symlink() {
            let target = fs::read_link(&path).map_err(err)?;
            let bytes = target.as_os_str().as_bytes();
            total = total
                .checked_add(bytes.len() as u64)
                .ok_or("Bundle size overflow")?;
            format!("L {name} {}\n", hex_digest(bytes))
        } else if meta.is_file() {
            total = total
                .checked_add(meta.len())
                .ok_or("Bundle size overflow")?;
            if total > maximum {
                return Err("Runtime bundle exceeds pinned size".into());
            }
            format!(
                "F {name} {} {}\n",
                meta.len(),
                hex_digest(&hash_file(&path, meta.len())?)
            )
        } else {
            return Err("Unsafe runtime bundle entry".into());
        };
        if total > maximum {
            return Err("Runtime bundle exceeds pinned size".into());
        }
        digest.update(record.as_bytes());
    }
    Ok((total, hex_digest(&digest.finalize())))
}

#[allow(clippy::items_after_statements)]
pub(super) fn inspect_layout(bundle: &Path) -> Result<Vec<PathBuf>, String> {
    fn directory(path: &Path) -> Result<(), String> {
        if !fs::symlink_metadata(path)
            .map_err(err)?
            .file_type()
            .is_dir()
        {
            return Err(format!("Expected directory: {}", path.display()));
        }
        Ok(())
    }
    fn regular(path: &Path) -> Result<(), String> {
        if !fs::symlink_metadata(path)
            .map_err(err)?
            .file_type()
            .is_file()
        {
            return Err(format!("Expected regular file: {}", path.display()));
        }
        Ok(())
    }
    directory(bundle)?;
    for path in [
        "Contents",
        "Contents/MacOS",
        "Contents/Frameworks",
        "Contents/Resources",
    ] {
        directory(&bundle.join(path))?;
    }
    for path in [
        WORKER,
        "Contents/Info.plist",
        "Contents/Resources/LICENSE-llama.cpp",
    ] {
        regular(&bundle.join(path))?;
    }
    let frameworks = bundle.join("Contents/Frameworks");
    let mut libraries = Vec::new();
    for entry in fs::read_dir(&frameworks).map_err(err)? {
        let entry = entry.map_err(err)?;
        let name = entry.file_name();
        let name = name.to_str().ok_or("Invalid library name")?;
        if !library_name(name) {
            return Err("Unexpected runtime framework".into());
        }
        let meta = fs::symlink_metadata(entry.path()).map_err(err)?;
        if meta.file_type().is_symlink() {
            let target = fs::read_link(entry.path()).map_err(err)?;
            if target.components().count() != 1 || !target.to_str().is_some_and(library_name) {
                return Err("Unsafe runtime library link".into());
            }
            let resolved = fs::canonicalize(frameworks.join(target)).map_err(err)?;
            if resolved.parent() != Some(fs::canonicalize(&frameworks).map_err(err)?.as_path())
                || !resolved
                    .file_name()
                    .and_then(|s| s.to_str())
                    .is_some_and(library_name)
            {
                return Err("Unsafe runtime library target".into());
            }
            regular(&resolved)?;
        } else if meta.is_file() {
            libraries.push(entry.path());
        } else {
            return Err("Invalid runtime framework entry".into());
        }
    }
    if libraries.is_empty() {
        return Err("Runtime contains no native libraries".into());
    }
    // No untrusted symlinks or special files elsewhere in the signed bundle.
    fn walk(path: &Path, frameworks: &Path) -> Result<(), String> {
        for entry in fs::read_dir(path).map_err(err)? {
            let entry = entry.map_err(err)?;
            let meta = fs::symlink_metadata(entry.path()).map_err(err)?;
            if meta.is_dir() {
                walk(&entry.path(), frameworks)?;
            } else if !(meta.is_file() || meta.file_type().is_symlink() && path == frameworks) {
                return Err("Unsafe runtime bundle entry".into());
            }
        }
        Ok(())
    }
    walk(bundle, &frameworks)?;
    Ok(libraries)
}
fn library_name(name: &str) -> bool {
    name.strip_prefix("lib")
        .and_then(|n| n.strip_suffix(".dylib"))
        .is_some_and(|n| {
            !n.is_empty()
                && n.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'.' || b == b'-')
        })
}
