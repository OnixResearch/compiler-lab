//! Bind the complete source tree to the pinned public archive.

use super::{Artifact, Pins, Setup, artifact, write_bytes};
use crate::validation::Session;
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};

const ARCHIVE_LIMIT: u64 = 512 * 1024 * 1024;
const SOURCE_LIMIT: u64 = 2 * 1024 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct SourceFile {
    bytes: u64,
    blake3: String,
}

#[derive(Serialize)]
pub(super) struct Evidence {
    pub repository: String,
    pub revision: String,
    pub url: String,
    pub root: PathBuf,
    pub archive_sha256: String,
    pub archive: Artifact,
    pub inventory: Artifact,
    pub files: usize,
    pub license: Artifact,
}

pub(super) struct Snapshot {
    root: PathBuf,
    files: BTreeMap<PathBuf, SourceFile>,
}

impl Snapshot {
    pub fn authenticate(session: &Session, setup: &Setup, pins: &Pins) -> Result<(Self, Evidence)> {
        let archive = fs::File::open(&setup.source_archive)?;
        ensure!(
            archive.metadata()?.is_file(),
            "The source archive is not a regular file: {}",
            setup.source_archive.display()
        );
        ensure!(
            archive.metadata()?.len() <= ARCHIVE_LIMIT,
            "The source archive exceeds its size bound"
        );
        let archive_hash = sha256(archive)?;
        ensure!(
            archive_hash == pins.source_sha256,
            "The Terrane source archive SHA-256 differs"
        );
        let files = archive_inventory(&setup.source_archive, &pins.source_revision)?;
        let snapshot = Self {
            root: setup.source_root.canonicalize()?,
            files,
        };
        snapshot.check()?;
        let archive_path = session.root.join("source/terrane.tar.gz");
        fs::create_dir_all(archive_path.parent().context("The archive has no parent")?)?;
        let mut source = fs::File::open(&setup.source_archive)?;
        let mut destination = session.budget.create_stdout(&archive_path)?;
        std::io::copy(&mut source, &mut destination)?;
        destination.flush()?;
        ensure!(
            sha256(fs::File::open(&archive_path)?)? == pins.source_sha256,
            "The retained source archive differs"
        );
        session.check_storage()?;
        session.write("source/inventory.json", &snapshot.files)?;
        let license = write_bytes(
            session,
            "source/LICENSE",
            &fs::read(snapshot.root.join("LICENSE"))?,
        )?;
        let evidence = Evidence {
            repository: pins.source_repository.clone(),
            revision: pins.source_revision.clone(),
            url: pins.source_url.clone(),
            root: snapshot.root.clone(),
            archive_sha256: pins.source_sha256.clone(),
            archive: artifact(&archive_path)?,
            inventory: artifact(&session.root.join("source/inventory.json"))?,
            files: snapshot.files.len(),
            license,
        };
        Ok((snapshot, evidence))
    }

    pub fn check(&self) -> Result<()> {
        let mut files = BTreeMap::new();
        directory_inventory(&self.root, &self.root, &mut files)?;
        ensure!(
            files == self.files,
            "The Terrane source file set or content differs from the pinned archive"
        );
        Ok(())
    }

    pub fn root(&self) -> &Path {
        &self.root
    }
}

fn sha256(mut input: fs::File) -> Result<String> {
    let mut hash = Sha256::new();
    let mut buffer = [0_u8; 65536];
    loop {
        let count = input.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        hash.update(&buffer[..count]);
    }
    Ok(format!("{:x}", hash.finalize()))
}

fn archive_inventory(archive: &Path, revision: &str) -> Result<BTreeMap<PathBuf, SourceFile>> {
    let decoder = flate2::read::GzDecoder::new(fs::File::open(archive)?);
    let mut archive = tar::Archive::new(decoder);
    let prefix = format!("terrane-{revision}");
    let mut files = BTreeMap::new();
    let mut total = 0_u64;
    for entry in archive.entries()? {
        let mut entry = entry?;
        if entry.header().entry_type().is_pax_global_extensions() {
            ensure!(
                entry.size() <= 64 * 1024,
                "The archive metadata exceeds its size bound"
            );
            continue;
        }
        let full = entry.path()?.into_owned();
        ensure!(
            full.components()
                .all(|part| matches!(part, Component::Normal(_))),
            "The source archive path is invalid"
        );
        let relative = full
            .strip_prefix(&prefix)
            .context("The source archive prefix differs")?;
        if entry.header().entry_type().is_dir() {
            continue;
        }
        ensure!(
            entry.header().entry_type().is_file() && !relative.as_os_str().is_empty(),
            "The source archive has an unsupported entry"
        );
        total = total
            .checked_add(entry.size())
            .context("The source archive size overflows")?;
        ensure!(
            total <= SOURCE_LIMIT && files.len() < 100_000,
            "The source archive exceeds its bounds"
        );
        let mut hash = blake3::Hasher::new();
        let mut buffer = [0_u8; 65536];
        loop {
            let count = entry.read(&mut buffer)?;
            if count == 0 {
                break;
            }
            hash.update(&buffer[..count]);
        }
        let file = SourceFile {
            bytes: entry.size(),
            blake3: hash.finalize().to_hex().to_string(),
        };
        ensure!(
            files.insert(relative.to_owned(), file).is_none(),
            "The source archive repeats a file"
        );
    }
    ensure!(!files.is_empty(), "The source archive has no files");
    Ok(files)
}

fn directory_inventory(
    root: &Path,
    directory: &Path,
    files: &mut BTreeMap<PathBuf, SourceFile>,
) -> Result<()> {
    for entry in fs::read_dir(directory)? {
        let path = entry?.path();
        let metadata = fs::symlink_metadata(&path)?;
        ensure!(
            !metadata.file_type().is_symlink(),
            "The Terrane source contains a symbolic link"
        );
        if metadata.is_dir() {
            directory_inventory(root, &path, files)?;
        } else {
            ensure!(
                metadata.is_file(),
                "The Terrane source contains a non-regular file"
            );
            let relative = path.strip_prefix(root)?.to_owned();
            files.insert(
                relative,
                SourceFile {
                    bytes: metadata.len(),
                    blake3: crate::validation::hash_file(&path)?,
                },
            );
            ensure!(
                files.len() <= 100_000,
                "The Terrane source file count exceeds its bound"
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The vendored package expression must match the digest that `pins.json` records.
    #[test]
    fn vendored_verus_expression_matches_its_pin() {
        let pins: serde_json::Value =
            serde_json::from_str(include_str!("pins.json")).expect("The pins parse");
        let pinned = pins["verus_nix_sha256"]
            .as_str()
            .expect("The pins hold the expression digest");
        let vendored = sha2::Sha256::digest(include_bytes!("verus.nix"));
        assert_eq!(
            format!("{vendored:x}"),
            pinned,
            "The vendored Verus expression differs from its pin"
        );
        assert!(
            pins["verus_nix_url"].as_str().is_some_and(
                |url| url.contains(pins["source_revision"].as_str().unwrap_or_default())
            ),
            "The expression pin names the pinned revision"
        );
    }

    #[test]
    fn source_inventory_accepts_git_archive_metadata_without_a_source_file() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("source.tar.gz");
        let encoder = flate2::write::GzEncoder::new(
            fs::File::create(&path).unwrap(),
            flate2::Compression::default(),
        );
        let mut archive = tar::Builder::new(encoder);
        let metadata = b"16 comment=test\n";
        let mut header = tar::Header::new_gnu();
        header.set_path("pax_global_header").unwrap();
        header.set_entry_type(tar::EntryType::new(b'g'));
        header.set_mode(0o644);
        header.set_size(metadata.len() as u64);
        header.set_cksum();
        archive.append(&header, &metadata[..]).unwrap();
        let content = b"source bytes";
        let mut header = tar::Header::new_gnu();
        header.set_path("terrane-revision/src/lib.rs").unwrap();
        header.set_mode(0o644);
        header.set_size(content.len() as u64);
        header.set_cksum();
        archive.append(&header, &content[..]).unwrap();
        archive.into_inner().unwrap().finish().unwrap();
        let files = archive_inventory(&path, "revision").unwrap();
        assert_eq!(
            files.keys().collect::<Vec<_>>(),
            [&PathBuf::from("src/lib.rs")]
        );
        assert_eq!(
            files[Path::new("src/lib.rs")].blake3,
            blake3::hash(content).to_hex().as_str()
        );
    }

    #[test]
    fn source_snapshot_rejects_changed_and_added_compiler_inputs() {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join("lib.rs"), b"original source").unwrap();
        let mut files = BTreeMap::new();
        directory_inventory(root.path(), root.path(), &mut files).unwrap();
        let snapshot = Snapshot {
            root: root.path().to_owned(),
            files,
        };
        fs::write(root.path().join("lib.rs"), b"changed source").unwrap();
        assert!(snapshot.check().is_err());
        fs::write(root.path().join("lib.rs"), b"original source").unwrap();
        fs::write(root.path().join("build.rs"), b"fn main() {}").unwrap();
        assert!(snapshot.check().is_err());
    }

    #[cfg(unix)]
    #[test]
    fn source_snapshot_rejects_external_source_links() {
        let root = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        fs::write(outside.path().join("lib.rs"), b"external source").unwrap();
        std::os::unix::fs::symlink(outside.path().join("lib.rs"), root.path().join("lib.rs"))
            .unwrap();
        assert!(directory_inventory(root.path(), root.path(), &mut BTreeMap::new()).is_err());
    }
}
