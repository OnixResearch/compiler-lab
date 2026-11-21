use super::{
    HOL, MODEL, checker, output_truncated, read_json, sha256_file, sha256_reader, write_bytes,
};
use crate::validation::{Session, find_tool, hash_file, process_passed};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::path::{Component, Path, PathBuf};
use std::process::Command;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Setup {
    schema: u32,
    proof_accepted: bool,
    nixpkgs: String,
    sources: Vec<Source>,
    checker: PathBuf,
    checker_expression_sha256: String,
    setup_command: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Source {
    repository: String,
    revision: String,
    hash: String,
    archive: PathBuf,
    source: PathBuf,
}

#[derive(Deserialize)]
struct BuildOutput {
    outputs: BTreeMap<String, PathBuf>,
}

pub(super) struct Tools {
    pub kernel: PathBuf,
    pub identity: serde_json::Value,
}

pub(super) fn prepare(root: &Path, session: &mut Session) -> Result<Tools> {
    let root = root.canonicalize().map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            crate::process::AbsentInput {
                subject: "The pinned proof setup".to_owned(),
                path: root.display().to_string(),
            }
            .into()
        } else {
            anyhow::Error::new(error).context(format!(
                "The pinned proof setup is unreadable at {}",
                root.display()
            ))
        }
    })?;
    let setup: Setup = read_json(&root.join("setup.json"), 1024 * 1024)?;
    ensure!(
        setup.schema == 2 && !setup.proof_accepted,
        "The proof setup schema or status differs"
    );
    ensure!(
        setup.nixpkgs == "f205b5574fd0cb7da5b702a2da51507b7f4fdd1b",
        "The tool source pin differs"
    );
    bind_source_records(&root, &setup.sources)?;
    let expression_hash = sha256_reader(&mut checker::EXPRESSION.as_bytes())?;
    ensure!(
        setup.checker_expression_sha256 == expression_hash,
        "The checker expression differs"
    );
    ensure!(
        setup
            .setup_command
            .iter()
            .any(|argument| argument.as_str() == checker::EXPRESSION),
        "The setup command differs"
    );
    let mut inventories = BTreeMap::new();
    for (repository, revision, hash, sri) in [
        (
            "jrh13/hol-light",
            HOL,
            "58850438cf40b60662d78911b44e1ecf406c0e00efd71a713fbce9020531ffa4",
            "sha256-WIUEOM9AtgZi14kRtE4ez0BsDgDv1xpxP7zpAgUx/6Q=",
        ),
        (
            "awslabs/s2n-bignum",
            MODEL,
            if cfg!(target_arch = "aarch64") {
                "8bc94f6221bca8027645fb3bfc5d9437151445f1af99bd7bc6f50ac6727d3625"
            } else {
                "64f1003e1848149822e9cbbb1f6029e0f9eba9d38283fc7df317d72f08e39b5d"
            },
            if cfg!(target_arch = "aarch64") {
                "sha256-i8lPYiG8qAJ2Rfs7/F2UNxUURfGvmb17xvUKxnJ9NiU="
            } else {
                "sha256-ZPEAPhhIFJgi6cu7H2Ap4PnrqdOCg/x98xfXLwjjm10="
            },
        ),
    ] {
        let source = setup
            .sources
            .iter()
            .find(|source| source.repository == repository)
            .context("A pinned source is absent")?;
        ensure!(
            source.revision == revision && source.hash == sri,
            "The source revision or identity differs"
        );
        let name = format!(
            "{}-{revision}",
            repository
                .rsplit('/')
                .next()
                .context("The repository name is absent")?
        );
        let expected_root = root.join(&name);
        let expected_archive = root.join(format!("{revision}.tar.gz"));
        regular_directory(&expected_root)?;
        regular_file(&expected_archive)?;
        ensure!(
            expected_root.canonicalize()? == expected_root
                && expected_archive.canonicalize()? == expected_archive,
            "A source record does not have its canonical execution root"
        );
        ensure!(
            sha256_file(&expected_archive)? == hash,
            "The pinned source archive differs"
        );
        inventories.insert(
            repository.to_owned(),
            authenticate_inventory(&expected_archive, &expected_root, &name)?,
        );
    }
    session.write("source-inventory.json", &inventories)?;
    write_bytes(
        session,
        "checker-expression.nix",
        checker::EXPRESSION.as_bytes(),
    )?;
    let nix = find_tool("nix")?;
    let mut build = Command::new(&nix);
    build.args([
        "--extra-experimental-features",
        "nix-command flakes",
        "build",
        "--offline",
        "--impure",
        "--no-link",
        "--json",
        "--expr",
        checker::EXPRESSION,
    ]);
    let output = session.run("authenticate-checker-derivation", &mut build)?;
    ensure!(
        process_passed(&output) && !output_truncated(&output),
        "The authenticated checker derivation did not complete"
    );
    let outputs: Vec<BuildOutput> = serde_json::from_str(&output.stdout)
        .context("Decode the authenticated checker derivation output")?;
    ensure!(
        outputs.len() == 1 && outputs[0].outputs.len() == 1,
        "The checker output set differs"
    );
    let checker_root = outputs[0]
        .outputs
        .get("out")
        .context("The checker output is absent")?;
    ensure!(
        checker_root.parent() == Some(Path::new("/nix/store"))
            && checker_root.canonicalize()? == *checker_root,
        "The checker output is not a canonical Nix store path"
    );
    ensure!(
        setup.checker == *checker_root && root.join("checker").canonicalize()? == *checker_root,
        "The retained checker root differs from the authenticated derivation"
    );
    let mut verify = Command::new(&nix);
    verify
        .args([
            "--extra-experimental-features",
            "nix-command flakes",
            "store",
            "verify",
            "--recursive",
            "--no-trust",
        ])
        .arg(checker_root);
    let verified = session.run("verify-checker-store-closure", &mut verify)?;
    ensure!(
        process_passed(&verified) && !output_truncated(&verified),
        "The checker store closure failed content verification"
    );
    let kernel = checker_root.join("bin/kernel");
    let identity = serde_json::json!({
        "nix": nix, "nix_blake3": hash_file(&nix)?,
        "checker_root": checker_root, "checker_expression_sha256": expression_hash,
        "kernel_binary_blake3": hash_file(&checker_root.join("hol/ocaml-hol"))?,
        "launcher_blake3": hash_file(&kernel)?,
        "authentication": "Pinned checker derivation and recursive Nix store NAR content verification. Caller-supplied binary hashes do not authorize admission.",
        "hol": HOL, "model": MODEL,
    });
    session.write("checker-identity.json", &identity)?;
    Ok(Tools { kernel, identity })
}

fn bind_source_records(root: &Path, sources: &[Source]) -> Result<()> {
    ensure!(sources.len() == 2, "The source record count differs");
    let repositories: BTreeSet<_> = sources
        .iter()
        .map(|source| source.repository.as_str())
        .collect();
    ensure!(
        repositories.len() == 2,
        "The source repositories are not unique"
    );
    for (repository, revision, name) in [
        ("jrh13/hol-light", HOL, "hol-light"),
        ("awslabs/s2n-bignum", MODEL, "s2n-bignum"),
    ] {
        let source = sources
            .iter()
            .find(|source| source.repository == repository)
            .context("A pinned source is absent")?;
        ensure!(
            source.revision == revision
                && source.source == root.join(format!("{name}-{revision}"))
                && source.archive == root.join(format!("{revision}.tar.gz")),
            "A repository record does not match its source and archive roots"
        );
    }
    Ok(())
}

fn regular_directory(path: &Path) -> Result<()> {
    ensure!(
        fs::symlink_metadata(path)?.file_type().is_dir(),
        "The source directory is not a regular directory: {}",
        path.display()
    );
    Ok(())
}

fn regular_file(path: &Path) -> Result<()> {
    ensure!(
        fs::symlink_metadata(path)?.file_type().is_file(),
        "The source file is not a regular file: {}",
        path.display()
    );
    Ok(())
}

fn authenticate_inventory(
    archive: &Path,
    root: &Path,
    root_name: &str,
) -> Result<BTreeMap<PathBuf, String>> {
    let mut files = BTreeMap::new();
    let mut directories = BTreeSet::from([PathBuf::new()]);
    let mut members = BTreeSet::new();
    let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(File::open(archive)?));
    for entry in archive.entries()? {
        let mut entry = entry?;
        if entry.header().entry_type().is_pax_global_extensions() {
            ensure!(
                entry.size() <= 64 * 1024,
                "The archive metadata exceeds its size bound"
            );
            continue;
        }
        let path = entry.path()?.into_owned();
        let mut components = path.components();
        ensure!(
            components.next() == Some(Component::Normal(root_name.as_ref())),
            "The archive root differs"
        );
        let relative: PathBuf = components.collect();
        ensure!(
            relative
                .components()
                .all(|part| matches!(part, Component::Normal(_)))
                && members.insert(relative.clone()),
            "The source archive has an invalid or duplicate path"
        );
        let kind = entry.header().entry_type();
        ensure!(
            kind.is_file() || kind.is_dir(),
            "The source archive contains a link or special file"
        );
        if kind.is_file() {
            ensure!(
                !relative.as_os_str().is_empty(),
                "The archive root is not a directory"
            );
            files.insert(relative.clone(), sha256_reader(&mut entry)?);
        } else {
            directories.insert(relative.clone());
        }
        for parent in relative.ancestors().skip(1) {
            directories.insert(parent.to_owned());
        }
    }
    let mut actual_files = BTreeSet::new();
    let mut actual_directories = BTreeSet::from([PathBuf::new()]);
    inspect_directory(
        root,
        Path::new(""),
        &mut actual_files,
        &mut actual_directories,
    )?;
    ensure!(
        actual_files == files.keys().cloned().collect::<BTreeSet<_>>()
            && actual_directories == directories,
        "The authenticated source inventory has absent or extra paths"
    );
    for (relative, expected) in &files {
        ensure!(
            sha256_file(&root.join(relative))? == *expected,
            "Pinned source differs: {}",
            relative.display()
        );
    }
    Ok(files)
}

fn inspect_directory(
    root: &Path,
    relative: &Path,
    files: &mut BTreeSet<PathBuf>,
    directories: &mut BTreeSet<PathBuf>,
) -> Result<()> {
    for entry in fs::read_dir(root.join(relative))? {
        let entry = entry?;
        let path = relative.join(entry.file_name());
        let kind = entry.file_type()?;
        if kind.is_dir() {
            directories.insert(path.clone());
            inspect_directory(root, &path, files, directories)?;
        } else {
            ensure!(
                kind.is_file(),
                "The source inventory contains a link or special file"
            );
            files.insert(path);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source_records(root: &Path) -> Vec<Source> {
        [
            ("jrh13/hol-light", HOL, "hol-light"),
            ("awslabs/s2n-bignum", MODEL, "s2n-bignum"),
        ]
        .into_iter()
        .map(|(repository, revision, name)| Source {
            repository: repository.into(),
            revision: revision.into(),
            hash: String::new(),
            archive: root.join(format!("{revision}.tar.gz")),
            source: root.join(format!("{name}-{revision}")),
        })
        .collect()
    }

    #[test]
    fn source_records_bind_repositories_to_exact_roots() {
        let root = Path::new("/proof-setup");
        let mut records = source_records(root);
        assert!(bind_source_records(root, &records).is_ok());
        records[0].source = records[1].source.clone();
        assert!(bind_source_records(root, &records).is_err());
        records = source_records(root);
        records[1].repository = records[0].repository.clone();
        assert!(bind_source_records(root, &records).is_err());
        records = source_records(root);
        records.push(source_records(root).remove(0));
        assert!(bind_source_records(root, &records).is_err());
    }

    fn inventory_fixture() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("source");
        fs::create_dir(&root).unwrap();
        fs::write(root.join("verified.ml"), b"let verified = true;;").unwrap();
        let archive = temp.path().join("source.tar.gz");
        let compressor = flate2::write::GzEncoder::new(
            File::create(&archive).unwrap(),
            flate2::Compression::default(),
        );
        let mut builder = tar::Builder::new(compressor);
        let metadata = b"16 comment=test\n";
        let mut header = tar::Header::new_gnu();
        header.set_path("pax_global_header").unwrap();
        header.set_entry_type(tar::EntryType::new(b'g'));
        header.set_mode(0o644);
        header.set_size(metadata.len() as u64);
        header.set_cksum();
        builder.append(&header, &metadata[..]).unwrap();
        let mut header = tar::Header::new_gnu();
        let bytes = b"let verified = true;;";
        header.set_size(bytes.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        builder
            .append_data(&mut header, "upstream/verified.ml", bytes.as_slice())
            .unwrap();
        builder.into_inner().unwrap().finish().unwrap();
        (temp, root, archive)
    }

    #[test]
    fn extra_launcher_or_shadow_library_cannot_enter_source_inventory() {
        let (_temp, root, archive) = inventory_fixture();
        assert!(authenticate_inventory(&archive, &root, "upstream").is_ok());
        fs::write(root.join("hol.sh"), b"echo forged-marker").unwrap();
        assert!(authenticate_inventory(&archive, &root, "upstream").is_err());
        fs::remove_file(root.join("hol.sh")).unwrap();
        fs::create_dir(root.join("Library")).unwrap();
        fs::write(root.join("Library/records.ml"), b"let shadow = true;;").unwrap();
        assert!(authenticate_inventory(&archive, &root, "upstream").is_err());
    }

    #[test]
    fn changed_verified_source_cannot_enter_inventory() {
        let (_temp, root, archive) = inventory_fixture();
        fs::write(root.join("verified.ml"), b"let verified = false;;").unwrap();
        assert!(authenticate_inventory(&archive, &root, "upstream").is_err());
    }
}
