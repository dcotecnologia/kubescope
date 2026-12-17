//! Unpack the zip of an extension without trusting it, ported from
//! `kubescope.extensions.archive`.
//!
//! The archive comes from a file the person picked or from a repository, so
//! nothing in it is believed: a name that leaves the folder, a link, a repeated
//! name, or more data than the limits allow is refused before it is written.

use std::collections::BTreeSet;
use std::fs;
use std::io::{Cursor, Read, Write};
use std::path::{Component, Path, PathBuf};

use sha2::{Digest, Sha256};

/// Bytes of the zip.
pub const MAX_ARCHIVE: usize = 20 * 1024 * 1024;
pub const MAX_FILES: usize = 2000;
/// Bytes once unpacked.
pub const MAX_UNPACKED: u64 = 50 * 1024 * 1024;
const CHUNK: usize = 64 * 1024;
/// What a repository carries that an extension does not need.
pub const IGNORED: [&str; 10] = [
    ".git",
    ".venv",
    "venv",
    "__pycache__",
    "node_modules",
    "dist",
    "build",
    ".pytest_cache",
    ".ruff_cache",
    "__MACOSX",
];

/// The archive cannot be unpacked; the message says why.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct ArchiveError(pub String);

fn refuse<T>(message: impl Into<String>) -> Result<T, ArchiveError> {
    Err(ArchiveError(message.into()))
}

fn io(error: std::io::Error) -> ArchiveError {
    ArchiveError(error.to_string())
}

fn unsafe_name(name: &str) -> bool {
    name.is_empty()
        || name.contains('\\')
        || name.starts_with('/')
        || name.chars().nth(1) == Some(':')
        || name.split('/').any(|part| part == "..")
}

/// Unpack the zip in `data` into the existing folder `destination`.
pub fn extract(data: &[u8], destination: &Path) -> Result<(), ArchiveError> {
    if data.len() > MAX_ARCHIVE {
        return refuse("The file is too big to be an extension");
    }
    let Ok(mut archive) = zip::ZipArchive::new(Cursor::new(data)) else {
        return refuse("It is not a zip file");
    };
    if archive.len() > MAX_FILES {
        return refuse("It has too many files");
    }
    let root = destination.canonicalize().map_err(io)?;
    let mut seen = BTreeSet::new();
    let mut written: u64 = 0;
    for index in 0..archive.len() {
        let mut entry = archive
            .by_index(index)
            .map_err(|e| ArchiveError(e.to_string()))?;
        let Ok(name) = entry.name().map(|name| name.to_string()) else {
            return refuse("It has a file with a name that is not valid");
        };
        if unsafe_name(&name) {
            return refuse(format!("It has a file with an unsafe name: {name:?}"));
        }
        if !seen.insert(name.clone()) {
            return refuse(format!("It has {name:?} twice"));
        }
        if entry
            .unix_mode()
            .is_some_and(|mode| mode & 0o170_000 == 0o120_000)
        {
            return refuse(format!("It has a link: {name:?}"));
        }
        let target = root.join(&name);
        if entry.is_dir() {
            fs::create_dir_all(&target).map_err(io)?;
            continue;
        }
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(io)?;
        }
        let mut out = fs::File::create(&target).map_err(io)?;
        let mut buffer = vec![0; CHUNK];
        loop {
            let n = entry.read(&mut buffer).map_err(io)?;
            if n == 0 {
                break;
            }
            written += n as u64;
            if written > MAX_UNPACKED {
                // the sizes it declares can lie
                return refuse("It is too big once unpacked");
            }
            out.write_all(&buffer[..n]).map_err(io)?;
        }
    }
    Ok(())
}

fn copy_into(
    here: &Path,
    target: &Path,
    count: &mut usize,
    written: &mut u64,
) -> Result<(), ArchiveError> {
    fs::create_dir_all(target).map_err(io)?;
    let mut folders = Vec::new();
    let mut files = Vec::new();
    for entry in fs::read_dir(here).map_err(io)? {
        let entry = entry.map_err(io)?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let kind = entry.file_type().map_err(io)?;
        if kind.is_dir() {
            if !IGNORED.contains(&name.as_str()) {
                folders.push(name);
            }
        } else if kind.is_symlink() {
            // a link to a folder is listed with the folders, so it is only refused
            // when it is not left out
            if !IGNORED.contains(&name.as_str()) || !entry.path().is_dir() {
                return refuse(format!("It has a link: {name:?}"));
            }
        } else {
            files.push(name);
        }
    }
    folders.sort();
    files.sort();
    for name in files {
        let path = here.join(&name);
        *count += 1;
        *written += path.metadata().map_err(io)?.len();
        if *count > MAX_FILES {
            return refuse("It has too many files");
        }
        if *written > MAX_UNPACKED {
            return refuse("It is too big");
        }
        fs::copy(&path, target.join(&name)).map_err(io)?;
    }
    for name in folders {
        copy_into(&here.join(&name), &target.join(&name), count, written)?;
    }
    Ok(())
}

/// Copy the folder `source` into the existing folder `destination`, under the
/// same limits as an archive: no links, and not more files or bytes than an
/// extension may have. What a repository carries besides the code (`.git`, a
/// virtual environment, caches) is left out.
pub fn copy_tree(source: &Path, destination: &Path) -> Result<(), ArchiveError> {
    let root = source.canonicalize().ok().filter(|p| p.is_dir());
    let Some(root) = root else {
        return refuse("It is not a folder");
    };
    copy_into(&root, destination, &mut 0, &mut 0)
}

/// Delete from an installed extension everything at the top of its folder that is
/// not in `keep`, what its manifest says is for production; the names removed.
pub fn prune(folder: &Path, keep: &BTreeSet<String>) -> Vec<String> {
    let mut names: Vec<(String, PathBuf)> = fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| (e.file_name().to_string_lossy().into_owned(), e.path()))
        .collect();
    names.sort();
    let mut removed = Vec::new();
    for (name, path) in names {
        if keep.contains(&name) {
            continue;
        }
        let is_dir = path.symlink_metadata().is_ok_and(|m| m.is_dir());
        let _ = if is_dir {
            fs::remove_dir_all(&path)
        } else {
            fs::remove_file(&path)
        };
        removed.push(name);
    }
    removed
}

fn files_under(root: &Path, here: &Path, found: &mut Vec<Vec<String>>) {
    for entry in fs::read_dir(here).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            files_under(root, &path, found);
        } else if path.is_file() {
            let parts = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .components()
                .filter_map(|c| match c {
                    Component::Normal(p) => Some(p.to_string_lossy().into_owned()),
                    _ => None,
                })
                .collect();
            found.push(parts);
        }
    }
}

/// The sha256 of the files under `root`: their paths and their content.
pub fn tree_digest(root: &Path) -> String {
    let mut found = Vec::new();
    files_under(root, root, &mut found);
    found.sort();
    let mut digest = Sha256::new();
    for parts in found {
        let relative = parts.join("/");
        digest.update(relative.as_bytes());
        digest.update([0]);
        digest.update(fs::read(root.join(&relative)).unwrap_or_default());
        digest.update([0]);
    }
    digest
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use zip::write::SimpleFileOptions;

    fn zip_of(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, content) in files {
            writer
                .start_file(*name, SimpleFileOptions::default())
                .unwrap();
            writer.write_all(content).unwrap();
        }
        writer.finish().unwrap().into_inner()
    }

    fn refused(data: &[u8]) -> String {
        let dir = tempfile::tempdir().unwrap();
        extract(data, dir.path()).unwrap_err().0
    }

    #[test]
    fn a_zip_is_unpacked_into_the_folder() {
        let dir = tempfile::tempdir().unwrap();
        extract(&zip_of(&[("a/b.txt", b"hi"), ("c.txt", b"yo")]), dir.path()).unwrap();
        assert_eq!(fs::read(dir.path().join("a/b.txt")).unwrap(), b"hi");
        assert_eq!(fs::read(dir.path().join("c.txt")).unwrap(), b"yo");
    }

    #[test]
    fn what_is_not_to_be_trusted_is_refused() {
        assert_eq!(refused(b"not a zip"), "It is not a zip file");
        assert!(
            refused(&zip_of(&[("../x", b"")])).starts_with("It has a file with an unsafe name")
        );
        assert!(refused(&zip_of(&[("/x", b"")])).starts_with("It has a file with an unsafe name"));
        assert!(
            refused(&zip_of(&[("C:/x", b"")])).starts_with("It has a file with an unsafe name")
        );
        assert!(
            refused(&zip_of(&[("a\\b", b"")])).starts_with("It has a file with an unsafe name")
        );
        assert_eq!(
            refused(&vec![0; MAX_ARCHIVE + 1]),
            "The file is too big to be an extension"
        );
    }

    #[test]
    fn a_link_in_the_zip_is_refused() {
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        writer
            .add_symlink("link", "/etc/passwd", SimpleFileOptions::default())
            .unwrap();
        assert_eq!(
            refused(&writer.finish().unwrap().into_inner()),
            "It has a link: \"link\""
        );
    }

    #[test]
    fn too_much_data_once_unpacked_is_refused() {
        let big = vec![0u8; usize::try_from(MAX_UNPACKED).unwrap() + 1];
        assert_eq!(
            refused(&zip_of(&[("big", &big)])),
            "It is too big once unpacked"
        );
    }

    #[test]
    fn a_folder_is_copied_without_what_a_repository_carries() {
        let from = tempfile::tempdir().unwrap();
        let to = tempfile::tempdir().unwrap();
        fs::create_dir_all(from.path().join("src")).unwrap();
        fs::create_dir_all(from.path().join(".git")).unwrap();
        fs::write(from.path().join("src/a.rs"), "x").unwrap();
        fs::write(from.path().join(".git/HEAD"), "y").unwrap();
        copy_tree(from.path(), to.path()).unwrap();
        assert!(to.path().join("src/a.rs").exists() && !to.path().join(".git").exists());
        assert_eq!(
            copy_tree(&from.path().join("nope"), to.path())
                .unwrap_err()
                .0,
            "It is not a folder"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_link_in_a_folder_is_refused() {
        let from = tempfile::tempdir().unwrap();
        let to = tempfile::tempdir().unwrap();
        fs::write(from.path().join("real"), "x").unwrap();
        std::os::unix::fs::symlink(from.path().join("real"), from.path().join("link")).unwrap();
        assert_eq!(
            copy_tree(from.path(), to.path()).unwrap_err().0,
            "It has a link: \"link\""
        );
    }

    #[test]
    fn pruning_keeps_only_what_is_listed_and_the_digest_follows_the_content() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("src")).unwrap();
        fs::create_dir_all(dir.path().join("tests")).unwrap();
        fs::write(dir.path().join("src/a"), "1").unwrap();
        fs::write(dir.path().join("LICENSE"), "l").unwrap();
        fs::write(dir.path().join("Makefile"), "m").unwrap();
        let before = tree_digest(dir.path());
        assert_eq!(before.len(), 64);
        let keep: BTreeSet<String> = ["src", "LICENSE"].iter().map(|s| s.to_string()).collect();
        assert_eq!(prune(dir.path(), &keep), ["Makefile", "tests"]);
        assert_ne!(tree_digest(dir.path()), before);
        assert_eq!(tree_digest(dir.path()), tree_digest(dir.path()));
    }
}
