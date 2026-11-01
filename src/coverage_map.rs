//! LLVM source-entry coverage from static object mappings and live counters.

use crate::coverage_runtime::Snapshot;
use anyhow::{Context, Result, bail, ensure};
use flate2::read::ZlibDecoder;
use md5::{Digest, Md5};
use object::{Object, ObjectSection, ObjectSymbol};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::io::Read;
use std::path::{Component, Path, PathBuf};

const PROFILE_VERSION: u64 = 11;
const CACHE_MAGIC: &[u8; 8] = b"CLCMAP04";
const HITS_MAGIC: &[u8; 8] = b"CLCHIT04";
const MAX_BLOCK: usize = 256 * 1024 * 1024;
const MAX_FILE: u64 = 1024 * 1024 * 1024;
type Location = (u32, u32);

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Function {
    name: u64,
    hash: u64,
    counters: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
enum Node {
    Zero,
    Counter { function: usize, index: usize },
    Add(usize, usize),
    Subtract(usize, usize),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Entry {
    file: usize,
    location: Location,
    // Multiple entry segments can share one coordinate.
    alternatives: Vec<usize>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct DynamicFile {
    file: usize,
    regions: Vec<ConditionalRegion>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct ConditionalRegion {
    region: PlanRegion,
    omit_if_active: Option<usize>,
    require_active: Vec<usize>,
}

/// Static source geometry and counter programs for one instrumented image.
#[derive(Debug, Serialize, Deserialize)]
pub struct CoverageMap {
    binary_hash: String,
    includes: Vec<String>,
    profile_version: u64,
    functions: Vec<Function>,
    nodes: Vec<Node>,
    files: Vec<String>,
    entries: Vec<Entry>,
    dynamic_files: Vec<DynamicFile>,
    identity: [u8; 32],
}

/// Dense source-entry feedback. The identity binds bits to one cache.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HitSet {
    identity: Option<[u8; 32]>,
    dimension: usize,
    words: Vec<u64>,
}

impl HitSet {
    pub fn count(&self) -> usize {
        self.words
            .iter()
            .map(|word| word.count_ones() as usize)
            .sum()
    }

    fn validate(&self) -> Result<()> {
        ensure!(
            self.words.len() == self.dimension.div_ceil(64),
            "Invalid feedback dimensions"
        );
        ensure!(
            self.identity.is_some() || (self.dimension == 0 && self.words.is_empty()),
            "Feedback has no cache identity"
        );
        if !self.dimension.is_multiple_of(64) {
            ensure!(
                self.words.last().copied().unwrap_or(0) >> (self.dimension % 64) == 0,
                "Feedback has out-of-range bits"
            );
        }
        Ok(())
    }

    fn compatible(&self, other: &Self) -> Result<()> {
        self.validate()?;
        other.validate()?;
        if self.identity.is_some() && other.identity.is_some() {
            ensure!(
                self.identity == other.identity && self.dimension == other.dimension,
                "Feedback cache identity or dimensions differ"
            );
        }
        Ok(())
    }

    pub fn difference(&self, previous: &Self) -> Result<Self> {
        self.compatible(previous)?;
        let mut result = self.clone();
        if previous.identity.is_some() {
            for (word, old) in result.words.iter_mut().zip(&previous.words) {
                *word &= !old;
            }
        }
        Ok(result)
    }

    pub fn extend(&mut self, incoming: Self) -> Result<()> {
        self.compatible(&incoming)?;
        if self.identity.is_none() {
            *self = incoming;
        } else if incoming.identity.is_some() {
            for (word, new) in self.words.iter_mut().zip(incoming.words) {
                *word |= new;
            }
        }
        Ok(())
    }

    pub fn write(&self, path: &Path) -> Result<()> {
        self.validate()?;
        let mut bytes = Vec::with_capacity(41 + self.words.len() * 8);
        bytes.push(u8::from(self.identity.is_some()));
        bytes.extend_from_slice(&self.identity.unwrap_or([0; 32]));
        bytes.extend_from_slice(&(self.dimension as u64).to_le_bytes());
        for word in &self.words {
            bytes.extend_from_slice(&word.to_le_bytes());
        }
        write_envelope(path, HITS_MAGIC, &bytes)
    }

    pub fn read(path: &Path) -> Result<Self> {
        let payload = read_envelope(path, HITS_MAGIC)?;
        let mut cursor = Cursor::new(&payload[48..]);
        let tag = cursor.take(1)?[0];
        ensure!(tag <= 1, "Invalid feedback identity tag");
        let identity: [u8; 32] = cursor.take(32)?.try_into().unwrap();
        let dimension = usize::try_from(cursor.u64()?)?;
        let count = dimension.div_ceil(64);
        ensure!(
            count <= cursor.remaining() / 8 && cursor.remaining() == count * 8,
            "Invalid feedback length"
        );
        ensure!(
            tag != 0 || identity == [0; 32],
            "Invalid empty feedback identity"
        );
        let mut words = Vec::with_capacity(count);
        for _ in 0..count {
            words.push(cursor.u64()?);
        }
        let result = Self {
            identity: (tag != 0).then_some(identity),
            dimension,
            words,
        };
        result.validate()?;
        Ok(result)
    }
}

/// Return the package version part of a cranelift-codegen version string.
///
/// cranelift-codegen appends the Git revision of its dependency checkout to
/// `VERSION`. LLVM source paths use the package directory name. That name has
/// the package version only, so a Git revision in the filter finds no sources.
pub fn source_package_version(version: &str) -> &str {
    match version.rsplit_once('-') {
        Some((package, revision))
            if revision.len() == 9 && revision.bytes().all(|byte| byte.is_ascii_hexdigit()) =>
        {
            package
        }
        _ => version,
    }
}

/// Retain codegen targets and add the frontend switch source.
pub fn compiler_source_filters(version: &str) -> [String; 2] {
    let version = source_package_version(version);
    [
        format!("/cranelift-codegen-{version}/"),
        format!("/cranelift-frontend-{version}/src/switch.rs"),
    ]
}

impl CoverageMap {
    /// Return the filename filters that this mapping used.
    pub fn filename_filters(&self) -> &[String] {
        &self.includes
    }

    pub fn from_binary(binary: &Path, includes: &[&str]) -> Result<Self> {
        ensure!(
            !includes.is_empty() && includes.iter().all(|include| !include.is_empty()),
            "Coverage filename filters are empty"
        );
        let bytes = fs::read(binary)
            .with_context(|| format!("Read instrumented image {}", binary.display()))?;
        ensure!(
            bytes.len() as u64 <= MAX_FILE,
            "Instrumented object exceeds the supported size"
        );
        let object =
            object::File::parse(bytes.as_slice()).context("Read instrumented object format")?;
        ensure!(
            matches!(
                object.format(),
                object::BinaryFormat::Elf | object::BinaryFormat::MachO
            ),
            "Unsupported coverage object format"
        );
        ensure!(
            object.is_64() && object.is_little_endian(),
            "Coverage requires a little-endian 64-bit object"
        );
        ensure!(
            matches!(
                object.kind(),
                object::ObjectKind::Executable | object::ObjectKind::Dynamic
            ),
            "Coverage requires a linked image"
        );
        let mut version = None;
        for symbol in object.symbols() {
            if symbol
                .name()
                .ok()
                .is_some_and(|name| name.trim_start_matches('_') == "llvm_profile_raw_version")
            {
                let section = object.section_by_index(
                    symbol
                        .section_index()
                        .context("Profile version has no section")?,
                )?;
                let data = section
                    .data_range(symbol.address(), 8)?
                    .context("Profile version is outside its section")?;
                let value =
                    u64::from_le_bytes(data.try_into().context("Invalid profile version size")?);
                ensure!(
                    version.is_none_or(|old| old == value),
                    "Conflicting profile version symbols"
                );
                version = Some(value);
            }
        }
        let version = version.context("Image has no LLVM profile version symbol")?;
        ensure!(
            version == PROFILE_VERSION,
            "Unsupported LLVM profile ABI {version}, expected {PROFILE_VERSION}"
        );
        let data = section(&object, "__llvm_prf_data")?;
        ensure!(data.len() % 72 == 0, "Invalid LLVM profile data length");
        let counter_data = section(&object, "__llvm_prf_cnts")?;
        ensure!(
            counter_data.len() % 8 == 0,
            "Invalid LLVM counter section length"
        );
        let data_address = object
            .section_by_name("__llvm_prf_data")
            .context("Missing profile data section")?
            .address();
        let counter_address = object
            .section_by_name("__llvm_prf_cnts")
            .context("Missing counter section")?
            .address();
        let mut schema = BTreeMap::new();
        for (index, record) in data.as_chunks::<72>().0.iter().enumerate() {
            let mut record = Cursor::new(record);
            let key = (record.u64()?, record.u64()?);
            let counter_pointer = record.u64()?;
            ensure!(
                record.u64()? == 0,
                "Uniform profile counters are not supported"
            );
            ensure!(
                record.u64()? == 0,
                "Profile bitmap pointers are not supported"
            );
            record.take(16)?;
            let counters = record.u32()? as usize;
            record.take(6)?;
            ensure!(
                u16::from_le_bytes(record.take(2)?.try_into().unwrap()) == 0,
                "Offload profile counters are not supported"
            );
            ensure!(
                record.u32()? == 0,
                "MC/DC profile bitmaps are not supported"
            );
            ensure!(
                counters > 0 && counters <= counter_data.len() / 8,
                "Invalid profile counter length"
            );
            let address = data_address
                .checked_add((index * 72) as u64)
                .context("Profile data address overflow")?
                .wrapping_add(counter_pointer);
            let offset = address
                .checked_sub(counter_address)
                .context("Profile counter pointer precedes its section")?;
            ensure!(
                offset % 8 == 0
                    && offset <= counter_data.len() as u64
                    && (counters as u64) <= (counter_data.len() as u64 - offset) / 8,
                "Profile counter pointer exceeds its section"
            );
            if let Some(old) = schema.insert(key, counters) {
                ensure!(old == counters, "Conflicting profile counter lengths");
            }
        }
        ensure!(!schema.is_empty(), "Image has no profile functions");
        let functions: Vec<_> = schema
            .iter()
            .map(|(&(name, hash), &counters)| Function {
                name,
                hash,
                counters,
            })
            .collect();
        let function_ids: BTreeMap<_, _> = functions
            .iter()
            .enumerate()
            .map(|(id, function)| ((function.name, function.hash), id))
            .collect();
        let names = read_names(section(&object, "__llvm_prf_names")?)?;
        let filenames = read_filename_tables(section(&object, "__llvm_covmap")?)?;
        let records = read_records(section(&object, "__llvm_covfun")?, &filenames)?;
        let mut result = Self {
            binary_hash: hex(blake3::hash(&bytes).as_bytes()),
            includes: includes
                .iter()
                .map(|include| (*include).to_owned())
                .collect(),
            profile_version: version,
            functions,
            nodes: vec![Node::Zero],
            files: Vec::new(),
            entries: Vec::new(),
            dynamic_files: Vec::new(),
            identity: [0; 32],
        };
        let mut file_regions: BTreeMap<String, Vec<ConditionalRegion>> = BTreeMap::new();
        let mut provenance: BTreeMap<(Vec<String>, String), Option<Vec<usize>>> = BTreeMap::new();
        for record in records {
            let name = names
                .get(&record.name)
                .context("Coverage function name hash is absent from profile names")?;
            let mut original = name.as_str();
            if let Some(first) = record.files.first()
                && original.starts_with(first)
            {
                original = original
                    .get(first.len() + 1..)
                    .context("Invalid profile function prefix")?;
            }
            let key = (record.name, record.hash);
            let function = function_ids.get(&key).copied();
            if function.is_none()
                && schema
                    .range((record.name, 0)..=(record.name, u64::MAX))
                    .next()
                    .is_some()
            {
                // LLVM omits function records with a profile hash mismatch.
                continue;
            }
            let omit_if_active =
                if record.regions.len() == 1 && record.regions[0].count == Counter::Zero {
                    function
                } else {
                    None
                };
            let provenance_key = (record.files.clone(), original.to_owned());
            let require_active = match provenance.get(&provenance_key) {
                Some(None) => continue,
                Some(Some(previous)) => previous.clone(),
                None => Vec::new(),
            };
            provenance.insert(
                provenance_key,
                omit_if_active.map(|function| {
                    let mut omitted = require_active.clone();
                    omitted.push(function);
                    omitted
                }),
            );
            let node_start = result.nodes.len();
            let roots = compile_expressions(&record, function, &mut result)?;
            if !record
                .files
                .iter()
                .any(|filename| includes.iter().any(|include| filename.contains(*include)))
            {
                result.nodes.truncate(node_start);
                continue;
            }
            for region in &record.regions {
                if region.kind == Kind::Branch {
                    continue;
                }
                let filename = &record.files[region.file];
                if !includes.iter().any(|include| filename.contains(*include)) {
                    continue;
                }
                let node = counter_node(region.count, &roots, function, &mut result)?;
                file_regions
                    .entry(filename.clone())
                    .or_default()
                    .push(ConditionalRegion {
                        region: PlanRegion {
                            start: region.start,
                            end: region.end,
                            kind: region.kind,
                            node,
                        },
                        omit_if_active,
                        require_active: require_active.clone(),
                    });
            }
        }
        let mut coordinates: BTreeMap<(String, Location), Vec<usize>> = BTreeMap::new();
        let mut dynamic = Vec::new();
        for (filename, regions) in file_regions {
            let name = relative_name(&filename, includes);
            if regions
                .iter()
                .any(|region| region.omit_if_active.is_some() || !region.require_active.is_empty())
            {
                for region in &regions {
                    coordinates
                        .entry((name.clone(), region.region.start))
                        .or_default();
                }
                dynamic.push((name, regions));
            } else {
                for (location, node) in plan_entries(
                    regions.into_iter().map(|region| region.region).collect(),
                    &mut result.nodes,
                ) {
                    coordinates
                        .entry((name.clone(), location))
                        .or_default()
                        .push(node);
                }
            }
        }
        for ((filename, location), alternatives) in coordinates {
            if result.files.last() != Some(&filename) {
                result.files.push(filename);
            }
            result.entries.push(Entry {
                file: result.files.len() - 1,
                location,
                alternatives,
            });
        }
        for (name, regions) in dynamic {
            let file = result
                .files
                .binary_search(&name)
                .expect("Dynamic file has source coordinates");
            result.dynamic_files.push(DynamicFile { file, regions });
        }
        ensure!(
            !result.entries.is_empty(),
            "Image has no source entries for filters {includes:?}"
        );
        result.compact_program();
        result.identity = result.compute_identity()?;
        result.validate()?;
        Ok(result)
    }

    pub fn binary_hash(&self) -> &str {
        &self.binary_hash
    }
    pub fn profile_version(&self) -> u64 {
        self.profile_version
    }

    pub fn verify_binary(&self, path: &Path) -> Result<()> {
        let mut file = fs::File::open(path)
            .with_context(|| format!("Read instrumented image {}", path.display()))?;
        let mut digest = blake3::Hasher::new();
        let mut buffer = [0u8; 64 * 1024];
        loop {
            let count = file.read(&mut buffer)?;
            if count == 0 {
                break;
            }
            digest.update(&buffer[..count]);
        }
        ensure!(
            hex(digest.finalize().as_bytes()) == self.binary_hash,
            "Coverage cache does not match the instrumented image"
        );
        Ok(())
    }

    fn compute_identity(&self) -> Result<[u8; 32]> {
        let payload = serde_json::to_vec(&(
            &self.binary_hash,
            &self.includes,
            self.profile_version,
            &self.functions,
            &self.nodes,
            &self.files,
            &self.entries,
            &self.dynamic_files,
        ))?;
        let mut digest = blake3::Hasher::new();
        digest.update(CACHE_MAGIC);
        digest.update(&payload);
        Ok(*digest.finalize().as_bytes())
    }

    fn compact_program(&mut self) {
        let mut needed = vec![false; self.nodes.len()];
        for entry in &self.entries {
            for &root in &entry.alternatives {
                needed[root] = true;
            }
        }
        for file in &self.dynamic_files {
            for region in &file.regions {
                needed[region.region.node] = true;
            }
        }
        for index in (0..self.nodes.len()).rev() {
            if needed[index]
                && let Node::Add(left, right) | Node::Subtract(left, right) = self.nodes[index]
            {
                needed[left] = true;
                needed[right] = true;
            }
        }
        let mut remap = vec![0; self.nodes.len()];
        let mut unique = HashMap::from([(Node::Zero, 0)]);
        let mut nodes = vec![Node::Zero];
        for (index, node) in self.nodes.iter().enumerate() {
            if !needed[index] {
                continue;
            }
            let node = match *node {
                Node::Add(left, right) => Node::Add(remap[left], remap[right]),
                Node::Subtract(left, right) => Node::Subtract(remap[left], remap[right]),
                _ => node.clone(),
            };
            let existing = match node {
                Node::Add(0, right) => Some(right),
                Node::Add(left, 0) | Node::Subtract(left, 0) => Some(left),
                Node::Subtract(left, right) if left == right => Some(0),
                _ => None,
            };
            if let Some(existing) = existing {
                remap[index] = existing;
                continue;
            }
            let next = nodes.len();
            let mapped = *unique.entry(node.clone()).or_insert_with(|| {
                nodes.push(node);
                next
            });
            remap[index] = mapped;
        }
        for entry in &mut self.entries {
            for root in &mut entry.alternatives {
                *root = remap[*root];
            }
            entry.alternatives.sort_unstable();
            entry.alternatives.dedup();
        }
        for file in &mut self.dynamic_files {
            for region in &mut file.regions {
                region.region.node = remap[region.region.node];
            }
        }
        self.nodes = nodes;
    }

    fn validate(&self) -> Result<()> {
        ensure!(
            self.profile_version == PROFILE_VERSION,
            "Unsupported cached profile ABI"
        );
        ensure!(
            self.binary_hash.len() == 64
                && self
                    .binary_hash
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)),
            "Invalid binary cache hash"
        );
        ensure!(
            !self.includes.is_empty() && self.includes.iter().all(|include| !include.is_empty()),
            "Cached filename filters are empty"
        );
        ensure!(
            self.identity == self.compute_identity()?,
            "Coverage cache identity mismatch"
        );
        ensure!(
            !self.functions.is_empty() && !self.nodes.is_empty() && !self.entries.is_empty(),
            "Coverage cache is empty"
        );
        let mut previous = None;
        for function in &self.functions {
            let key = (function.name, function.hash);
            ensure!(
                previous.is_none_or(|old| old < key)
                    && function.counters > 0
                    && function.counters <= MAX_BLOCK / 8,
                "Invalid cached function schema"
            );
            previous = Some(key);
        }
        for (index, node) in self.nodes.iter().enumerate() {
            match *node {
                Node::Zero => {}
                Node::Counter { function, index } => {
                    ensure!(
                        function < self.functions.len()
                            && index < self.functions[function].counters,
                        "Invalid cached counter index"
                    );
                }
                Node::Add(left, right) | Node::Subtract(left, right) => ensure!(
                    left < index && right < index,
                    "Invalid cached expression order"
                ),
            }
        }
        ensure!(
            self.files
                .iter()
                .all(|name| !name.is_empty() && !name.contains('\0'))
                && self.files.windows(2).all(|pair| pair[0] < pair[1]),
            "Invalid cached filenames"
        );
        let mut previous = None;
        for entry in &self.entries {
            ensure!(
                entry.file < self.files.len() && entry.location.0 > 0 && entry.location.1 > 0,
                "Invalid cached source coordinate"
            );
            let key = (entry.file, entry.location);
            ensure!(
                previous.is_none_or(|old| old < key),
                "Unsorted cached source entries"
            );
            previous = Some(key);
            ensure!(
                entry
                    .alternatives
                    .iter()
                    .all(|&node| node < self.nodes.len()),
                "Invalid cached source expression"
            );
            ensure!(
                !entry.alternatives.is_empty()
                    || self.dynamic_files.iter().any(|file| file.file == entry.file
                        && file
                            .regions
                            .iter()
                            .any(|region| region.region.start == entry.location)),
                "Cached source entry has no expression or dynamic geometry"
            );
        }
        for file in &self.dynamic_files {
            ensure!(
                file.file < self.files.len() && !file.regions.is_empty(),
                "Invalid dynamic source file"
            );
            for conditional in &file.regions {
                let region = &conditional.region;
                ensure!(
                    region.node < self.nodes.len()
                        && region.start <= region.end
                        && region.start.0 > 0
                        && region.start.1 > 0
                        && region.end.0 > 0
                        && region.kind != Kind::Branch,
                    "Invalid dynamic source region"
                );
                ensure!(
                    conditional
                        .omit_if_active
                        .is_none_or(|function| function < self.functions.len()),
                    "Invalid dynamic function index"
                );
                ensure!(
                    conditional
                        .require_active
                        .iter()
                        .all(|&function| function < self.functions.len()),
                    "Invalid provenance function index"
                );
                ensure!(
                    self.entries
                        .binary_search_by_key(&(file.file, region.start), |entry| (
                            entry.file,
                            entry.location
                        ))
                        .is_ok(),
                    "Dynamic source coordinate is absent"
                );
            }
        }
        Ok(())
    }

    pub fn write(&self, path: &Path) -> Result<()> {
        self.validate()?;
        write_envelope(path, CACHE_MAGIC, &serde_json::to_vec(self)?)
    }

    pub fn read(path: &Path) -> Result<Self> {
        let payload = read_envelope(path, CACHE_MAGIC)?;
        let result: Self =
            serde_json::from_slice(&payload[48..]).context("Decode coverage cache")?;
        result.validate()?;
        Ok(result)
    }

    pub fn evaluate(&self, snapshot: &Snapshot) -> Result<HitSet> {
        ensure!(
            snapshot.version == self.profile_version,
            "Snapshot profile ABI differs from coverage cache"
        );
        let mut counters = vec![None; self.functions.len()];
        for function in &snapshot.functions {
            let key = (function.name_hash, function.func_hash);
            let index = self
                .functions
                .binary_search_by_key(&key, |entry| (entry.name, entry.hash))
                .map_err(|_| {
                    anyhow::anyhow!("Snapshot function is absent from the cached image: {key:?}")
                })?;
            ensure!(counters[index].is_none(), "Duplicate snapshot function");
            ensure!(
                function.counters.len() == self.functions[index].counters,
                "Snapshot counter length differs from cached image"
            );
            counters[index] = Some(function.counters.as_slice());
        }
        let mut values: Vec<u64> = Vec::with_capacity(self.nodes.len());
        for node in &self.nodes {
            // LLVM evaluates signed i64 expressions, then stores their bits as u64.
            let value = match *node {
                Node::Zero => 0u64,
                Node::Counter { function, index } => {
                    counters[function].map_or(0, |counts| counts[index])
                }
                Node::Add(left, right) => values[left].wrapping_add(values[right]),
                Node::Subtract(left, right) => values[left].wrapping_sub(values[right]),
            };
            values.push(value);
        }
        let mut hits = HitSet {
            identity: Some(self.identity),
            dimension: self.entries.len(),
            words: vec![0; self.entries.len().div_ceil(64)],
        };
        for (index, entry) in self.entries.iter().enumerate() {
            if entry.alternatives.iter().any(|&node| values[node] != 0) {
                hits.words[index / 64] |= 1 << (index % 64);
            }
        }
        for file in &self.dynamic_files {
            let regions = file
                .regions
                .iter()
                .filter(|region| {
                    !region.omit_if_active.is_some_and(|function| {
                        counters[function].is_some_and(|counts| counts[0] > 0)
                    }) && region
                        .require_active
                        .iter()
                        .all(|&function| counters[function].is_some_and(|counts| counts[0] > 0))
                })
                .map(|region| region.region.clone())
                .collect();
            let entries = plan_entries_with(regions, |left, right| {
                values.push(values[left].wrapping_add(values[right]));
                values.len() - 1
            });
            for (location, node) in entries {
                if values[node] != 0 {
                    let index = self
                        .entries
                        .binary_search_by_key(&(file.file, location), |entry| {
                            (entry.file, entry.location)
                        })
                        .expect("Dynamic entry has a cached coordinate");
                    hits.words[index / 64] |= 1 << (index % 64);
                }
            }
        }
        Ok(hits)
    }

    pub fn validate_hits(&self, hits: &HitSet) -> Result<()> {
        hits.validate()?;
        ensure!(
            hits.identity == Some(self.identity) && hits.dimension == self.entries.len(),
            "Feedback does not belong to this coverage cache"
        );
        Ok(())
    }

    pub fn entries(&self, hits: &HitSet) -> Result<BTreeMap<String, BTreeSet<Location>>> {
        self.validate_hits(hits)?;
        let mut result = BTreeMap::new();
        for (word_index, &word) in hits.words.iter().enumerate() {
            let mut remaining = word;
            while remaining != 0 {
                let bit = remaining.trailing_zeros() as usize;
                let entry = &self.entries[word_index * 64 + bit];
                result
                    .entry(self.files[entry.file].clone())
                    .or_insert_with(BTreeSet::new)
                    .insert(entry.location);
                remaining &= remaining - 1;
            }
        }
        Ok(result)
    }
}

fn section<'data>(object: &object::File<'data>, name: &str) -> Result<&'data [u8]> {
    let mut found = None;
    for section in object.sections() {
        if section.name()? == name {
            ensure!(found.is_none(), "Duplicate LLVM section {name}");
            found = Some(section.data()?);
        }
    }
    found.with_context(|| format!("Image has no {name} section"))
}

fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut result = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        result.push(DIGITS[(byte >> 4) as usize] as char);
        result.push(DIGITS[(byte & 15) as usize] as char);
    }
    result
}

fn write_envelope(path: &Path, magic: &[u8; 8], payload: &[u8]) -> Result<()> {
    use std::io::Write;
    ensure!(
        payload.len() as u64 <= MAX_FILE,
        "Coverage file is too large"
    );
    let mut file = fs::File::create(path)
        .with_context(|| format!("Create coverage file {}", path.display()))?;
    file.write_all(magic)?;
    file.write_all(&(payload.len() as u64).to_le_bytes())?;
    file.write_all(blake3::hash(payload).as_bytes())?;
    file.write_all(payload)?;
    Ok(())
}

fn read_envelope(path: &Path, magic: &[u8; 8]) -> Result<Vec<u8>> {
    let file =
        fs::File::open(path).with_context(|| format!("Read coverage file {}", path.display()))?;
    ensure!(
        file.metadata()?.len() <= MAX_FILE + 48,
        "Coverage file is too large"
    );
    let mut bytes = Vec::new();
    file.take(MAX_FILE + 49).read_to_end(&mut bytes)?;
    let mut cursor = Cursor::new(&bytes);
    ensure!(cursor.take(8)? == magic, "Unsupported coverage file format");
    let length = usize::try_from(cursor.u64()?)?;
    let checksum = cursor.take(32)?;
    ensure!(
        length == cursor.remaining(),
        "Coverage file length mismatch"
    );
    let payload = cursor.take(length)?;
    ensure!(
        blake3::hash(payload).as_bytes() == checksum,
        "Coverage file checksum mismatch"
    );
    Ok(bytes)
}

struct Cursor<'a> {
    data: &'a [u8],
    position: usize,
}
impl<'a> Cursor<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, position: 0 }
    }
    fn remaining(&self) -> usize {
        self.data.len() - self.position
    }
    fn take(&mut self, count: usize) -> Result<&'a [u8]> {
        ensure!(count <= self.remaining(), "Truncated LLVM coverage data");
        let start = self.position;
        self.position += count;
        Ok(&self.data[start..self.position])
    }
    fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn u64(&mut self) -> Result<u64> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
    fn leb(&mut self) -> Result<u64> {
        let mut result = 0u64;
        for shift in (0..70).step_by(7) {
            let byte = self.take(1)?[0];
            ensure!(shift < 63 || byte <= 1, "LLVM ULEB128 overflow");
            result |= u64::from(byte & 127) << shift;
            if byte & 128 == 0 {
                return Ok(result);
            }
        }
        bail!("Invalid LLVM ULEB128")
    }
    fn uint(&mut self) -> Result<u32> {
        let value = self.leb()?;
        ensure!(
            value < u64::from(u32::MAX),
            "LLVM mapping integer exceeds its range"
        );
        Ok(value as u32)
    }
    fn size(&mut self) -> Result<usize> {
        let value = usize::try_from(self.leb()?)?;
        ensure!(
            value <= self.remaining(),
            "LLVM mapping length exceeds its buffer"
        );
        Ok(value)
    }
    fn string(&mut self) -> Result<String> {
        let length = self.size()?;
        let value =
            std::str::from_utf8(self.take(length)?).context("LLVM filename is not UTF-8")?;
        ensure!(!value.contains('\0'), "LLVM filename contains a null byte");
        Ok(value.to_owned())
    }
    fn align(&mut self) -> Result<()> {
        let padding = (8 - self.position % 8) % 8;
        if padding <= self.remaining() {
            ensure!(
                self.take(padding)?.iter().all(|&byte| byte == 0),
                "Nonzero LLVM section padding"
            );
        } else {
            ensure!(
                self.data[self.position..].iter().all(|&byte| byte == 0),
                "Invalid LLVM trailing padding"
            );
            self.position = self.data.len();
        }
        Ok(())
    }
}

fn decompress(data: &[u8], expected: usize) -> Result<Vec<u8>> {
    ensure!(expected <= MAX_BLOCK, "LLVM compressed block is too large");
    let mut decoder = ZlibDecoder::new(data);
    let mut result = Vec::new();
    decoder
        .by_ref()
        .take(expected as u64 + 1)
        .read_to_end(&mut result)
        .context("Decode LLVM zlib block")?;
    ensure!(
        result.len() == expected && decoder.total_in() == data.len() as u64,
        "LLVM compressed block length mismatch"
    );
    Ok(result)
}

fn md5_hash(bytes: &[u8]) -> u64 {
    let digest = Md5::digest(bytes);
    u64::from_le_bytes(digest[..8].try_into().unwrap())
}

fn read_names(data: &[u8]) -> Result<HashMap<u64, String>> {
    let mut cursor = Cursor::new(data);
    let mut names = HashMap::new();
    while cursor.remaining() != 0 {
        let expected = usize::try_from(cursor.leb()?)?;
        ensure!(
            expected > 0 && expected <= MAX_BLOCK,
            "Invalid LLVM names block length"
        );
        let compressed = cursor.size()?;
        let storage;
        let block = if compressed == 0 {
            cursor.take(expected)?
        } else {
            storage = decompress(cursor.take(compressed)?, expected)?;
            &storage
        };
        for name in block.split(|&byte| byte == 1) {
            ensure!(
                !name.is_empty() && !name.contains(&0),
                "Invalid LLVM profile name"
            );
            let value = std::str::from_utf8(name)
                .context("LLVM profile name is not UTF-8")?
                .to_owned();
            if let Some(old) = names.insert(md5_hash(name), value.clone()) {
                ensure!(old == value, "LLVM profile name hash collision");
            }
        }
        while cursor.remaining() > 0 && cursor.data[cursor.position] == 0 {
            cursor.position += 1;
        }
    }
    Ok(names)
}

fn read_filename_tables(data: &[u8]) -> Result<HashMap<u64, Vec<String>>> {
    let mut cursor = Cursor::new(data);
    let mut tables = HashMap::new();
    while cursor.remaining() != 0 {
        ensure!(
            cursor.u32()? == 0,
            "Unsupported inline LLVM coverage records"
        );
        let length = cursor.u32()? as usize;
        ensure!(
            cursor.u32()? == 0,
            "Unsupported inline LLVM coverage mapping"
        );
        let version = cursor.u32()?;
        ensure!(
            version == 6,
            "Unsupported LLVM coverage mapping version {version}, expected 6"
        );
        let block = cursor.take(length)?;
        let mut encoded = Cursor::new(block);
        let count = encoded.size()?;
        ensure!(count > 0, "Empty LLVM filename table");
        let expected = usize::try_from(encoded.leb()?)?;
        ensure!(expected <= MAX_BLOCK, "LLVM filename table is too large");
        let compressed = encoded.size()?;
        let storage;
        let raw = if compressed == 0 {
            encoded.take(expected)?
        } else {
            storage = decompress(encoded.take(compressed)?, expected)?;
            &storage
        };
        ensure!(
            encoded.remaining() == 0,
            "Trailing LLVM filename table bytes"
        );
        let mut raw = Cursor::new(raw);
        ensure!(count <= raw.remaining(), "Invalid LLVM filename count");
        let cwd = raw.string()?;
        let mut files = vec![cwd.clone()];
        for _ in 1..count {
            let name = raw.string()?;
            let path = Path::new(&name);
            files.push(if path.is_absolute() {
                name
            } else {
                normalize_path(&Path::new(&cwd).join(path))?
            });
        }
        ensure!(raw.remaining() == 0, "Trailing LLVM filename bytes");
        if let Some(old) = tables.insert(md5_hash(block), files.clone()) {
            ensure!(old == files, "LLVM filename hash collision");
        }
        cursor.align()?;
    }
    Ok(tables)
}

fn normalize_path(path: &Path) -> Result<String> {
    let mut result = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if !result.pop() && !path.is_absolute() {
                    result.push("..");
                }
            }
            other => result.push(other.as_os_str()),
        }
    }
    Ok(result
        .to_str()
        .context("LLVM source path is not UTF-8")?
        .to_owned())
}

fn relative_name(filename: &str, includes: &[&str]) -> String {
    for include in includes {
        if include.starts_with('/')
            && include.len() > 2
            && let Some(index) = filename.find(*include)
        {
            if include.ends_with('/') {
                return filename[index + include.len()..].to_owned();
            }
            // File filters retain the package name to prevent coordinate collisions.
            return filename[index + 1..].to_owned();
        }
    }
    filename.to_owned()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Counter {
    Zero,
    Value(usize),
    Expression(usize),
}
#[derive(Clone, Debug)]
struct Expression {
    add: bool,
    left: Counter,
    right: Counter,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
enum Kind {
    Code,
    Expansion,
    Skipped,
    Gap,
    Branch,
}
#[derive(Clone, Debug)]
struct Region {
    file: usize,
    expanded: Option<usize>,
    kind: Kind,
    start: Location,
    end: Location,
    count: Counter,
    false_count: Counter,
}
#[derive(Debug)]
struct Record {
    name: u64,
    hash: u64,
    files: Vec<String>,
    expressions: Vec<Expression>,
    regions: Vec<Region>,
}
impl Record {
    fn dummy(&self) -> bool {
        self.hash == 0
            && self.files.len() == 1
            && self.expressions.is_empty()
            && self.regions.len() == 1
            && self.regions[0].count == Counter::Zero
    }
}

fn decode_counter(
    value: u32,
    expressions: &mut [Expression],
    kinds: &mut [Option<bool>],
) -> Result<Counter> {
    match value & 3 {
        0 => {
            ensure!(value == 0, "Invalid zero counter encoding");
            Ok(Counter::Zero)
        }
        1 => Ok(Counter::Value((value >> 2) as usize)),
        tag => {
            let index = (value >> 2) as usize;
            ensure!(
                index < expressions.len(),
                "LLVM expression index is outside its table"
            );
            let add = tag == 3;
            ensure!(
                kinds[index].is_none_or(|old| old == add),
                "Conflicting LLVM expression kinds"
            );
            kinds[index] = Some(add);
            expressions[index].add = add;
            Ok(Counter::Expression(index))
        }
    }
}

fn read_records(data: &[u8], filenames: &HashMap<u64, Vec<String>>) -> Result<Vec<Record>> {
    let mut cursor = Cursor::new(data);
    let mut records: Vec<Record> = Vec::new();
    let mut names: HashMap<u64, usize> = HashMap::new();
    while cursor.remaining() != 0 {
        let name = cursor.u64()?;
        let length = cursor.u32()? as usize;
        let hash = cursor.u64()?;
        let reference = cursor.u64()?;
        let files = filenames
            .get(&reference)
            .context("LLVM coverage record has an unknown filename hash")?;
        let record = read_record(name, hash, cursor.take(length)?, files)?;
        if let Some(&index) = names.get(&name) {
            if records[index].dummy() && !record.dummy() {
                records[index] = record;
            }
        } else {
            names.insert(name, records.len());
            records.push(record);
        }
        cursor.align()?;
    }
    Ok(records)
}

fn read_record(name: u64, hash: u64, data: &[u8], table: &[String]) -> Result<Record> {
    let mut cursor = Cursor::new(data);
    let count = cursor.size()?;
    ensure!(count > 0, "LLVM coverage record has no files");
    let mut files = Vec::with_capacity(count);
    for _ in 0..count {
        let index = usize::try_from(cursor.leb()?)?;
        files.push(
            table
                .get(index)
                .context("LLVM filename index is outside its table")?
                .clone(),
        );
    }
    let count = cursor.size()?;
    ensure!(
        count <= cursor.remaining() / 2,
        "LLVM expression table exceeds its buffer"
    );
    let mut expressions = vec![
        Expression {
            add: false,
            left: Counter::Zero,
            right: Counter::Zero
        };
        count
    ];
    let mut kinds = vec![None; count];
    for index in 0..count {
        let left = decode_counter(cursor.uint()?, &mut expressions, &mut kinds)?;
        let right = decode_counter(cursor.uint()?, &mut expressions, &mut kinds)?;
        expressions[index].left = left;
        expressions[index].right = right;
    }
    let mut regions = Vec::new();
    for file in 0..files.len() {
        let count = cursor.size()?;
        ensure!(
            count <= cursor.remaining() / 5,
            "LLVM region table exceeds its buffer"
        );
        let mut line = 0u32;
        for _ in 0..count {
            let encoded = cursor.uint()?;
            let mut kind = Kind::Code;
            let mut expanded = None;
            let mut counter = Counter::Zero;
            let mut false_count = Counter::Zero;
            if encoded & 3 != 0 {
                counter = decode_counter(encoded, &mut expressions, &mut kinds)?;
            } else if encoded & 4 != 0 {
                kind = Kind::Expansion;
                let target = (encoded >> 3) as usize;
                ensure!(
                    target < files.len() && target != file,
                    "Invalid LLVM expansion file index"
                );
                expanded = Some(target);
            } else {
                match encoded >> 3 {
                    0 => {}
                    2 => kind = Kind::Skipped,
                    4 => {
                        kind = Kind::Branch;
                        counter = decode_counter(cursor.uint()?, &mut expressions, &mut kinds)?;
                        false_count = decode_counter(cursor.uint()?, &mut expressions, &mut kinds)?;
                    }
                    5 | 6 => bail!("MC/DC coverage mapping is not supported"),
                    _ => bail!("Unsupported LLVM coverage region kind"),
                }
            }
            line = line
                .checked_add(cursor.uint()?)
                .context("LLVM source line overflow")?;
            let column = u32::try_from(cursor.leb()?).context("LLVM source column overflow")?;
            let end_line = line
                .checked_add(cursor.uint()?)
                .context("LLVM source end line overflow")?;
            let mut end_column = cursor.uint()?;
            if end_column & (1 << 31) != 0 {
                ensure!(matches!(kind, Kind::Code), "Invalid LLVM gap region kind");
                kind = Kind::Gap;
                end_column &= !(1 << 31);
            }
            let (column, end_column) = if column == 0 && end_column == 0 {
                (1, u32::MAX)
            } else {
                (column, end_column)
            };
            let start = (line, column);
            let end = (end_line, end_column);
            ensure!(
                line > 0 && column > 0 && start <= end,
                "Invalid LLVM source region range"
            );
            regions.push(Region {
                file,
                expanded,
                kind,
                start,
                end,
                count: counter,
                false_count,
            });
        }
    }
    ensure!(
        cursor.remaining() == 0 && !regions.is_empty(),
        "Invalid LLVM coverage record length"
    );
    resolve_expansions(&mut regions, files.len())?;
    Ok(Record {
        name,
        hash,
        files,
        expressions,
        regions,
    })
}

fn resolve_expansions(regions: &mut [Region], files: usize) -> Result<()> {
    let mut first = vec![None; files];
    let mut parents = vec![None; files];
    for (index, region) in regions.iter().enumerate() {
        first[region.file].get_or_insert(index);
        if let Some(target) = region.expanded {
            ensure!(
                parents[target].replace(region.file).is_none(),
                "Duplicate LLVM expansion target"
            );
        }
    }
    for start in 0..files {
        let mut current = Some(start);
        let mut steps = 0;
        while let Some(file) = current {
            ensure!(steps < files, "Cyclic LLVM expansion graph");
            current = parents[file];
            steps += 1;
        }
    }
    for index in 0..regions.len() {
        if let Some(target) = regions[index].expanded {
            let mut next = *first[target]
                .as_ref()
                .context("LLVM expansion target has no regions")?;
            while let Some(target) = regions[next].expanded {
                next = first[target].context("LLVM expansion target has no regions")?;
            }
            regions[index].count = regions[next].count;
        }
    }
    Ok(())
}

fn counter_node(
    counter: Counter,
    expressions: &[usize],
    function: Option<usize>,
    map: &mut CoverageMap,
) -> Result<usize> {
    match counter {
        Counter::Zero => Ok(0),
        Counter::Value(index) => {
            if let Some(function) = function {
                ensure!(
                    index < map.functions[function].counters,
                    "LLVM counter index exceeds the profile function length"
                );
                map.nodes.push(Node::Counter { function, index });
                Ok(map.nodes.len() - 1)
            } else {
                Ok(0)
            }
        }
        Counter::Expression(index) => expressions
            .get(index)
            .copied()
            .filter(|&node| node != usize::MAX)
            .context("Invalid LLVM expression dependency"),
    }
}

fn compile_expressions(
    record: &Record,
    function: Option<usize>,
    map: &mut CoverageMap,
) -> Result<Vec<usize>> {
    let mut roots = vec![usize::MAX; record.expressions.len()];
    let mut state = vec![0u8; record.expressions.len()];
    let mut stack = Vec::new();
    for root in 0..record.expressions.len() {
        if state[root] == 2 {
            continue;
        }
        stack.push((root, false));
        while let Some((index, finish)) = stack.pop() {
            ensure!(
                index < record.expressions.len(),
                "LLVM expression index is outside its table"
            );
            if finish {
                let expression = &record.expressions[index];
                let left = counter_node(expression.left, &roots, function, map)?;
                let right = counter_node(expression.right, &roots, function, map)?;
                map.nodes.push(if expression.add {
                    Node::Add(left, right)
                } else {
                    Node::Subtract(left, right)
                });
                roots[index] = map.nodes.len() - 1;
                state[index] = 2;
            } else if state[index] != 2 {
                ensure!(state[index] == 0, "Cyclic LLVM counter expression");
                state[index] = 1;
                stack.push((index, true));
                let expression = &record.expressions[index];
                for counter in [expression.right, expression.left] {
                    if let Counter::Expression(child) = counter {
                        stack.push((child, false));
                    }
                }
            }
        }
    }
    for region in &record.regions {
        // Branch counters remain separate from source-entry geometry.
        counter_node(region.count, &roots, function, map)?;
        counter_node(region.false_count, &roots, function, map)?;
    }
    Ok(roots)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct PlanRegion {
    start: Location,
    end: Location,
    kind: Kind,
    node: usize,
}

fn plan_entries(regions: Vec<PlanRegion>, nodes: &mut Vec<Node>) -> Vec<(Location, usize)> {
    plan_entries_with(regions, |left, right| {
        nodes.push(Node::Add(left, right));
        nodes.len() - 1
    })
}

fn plan_entries_with(
    mut regions: Vec<PlanRegion>,
    mut add: impl FnMut(usize, usize) -> usize,
) -> Vec<(Location, usize)> {
    regions.sort_unstable_by(|left, right| {
        left.start
            .cmp(&right.start)
            .then_with(|| right.end.cmp(&left.end))
            .then_with(|| left.kind.cmp(&right.kind))
    });
    let mut combined: Vec<PlanRegion> = Vec::new();
    for region in regions {
        if let Some(active) = combined.last_mut()
            && active.start == region.start
            && active.end == region.end
        {
            if active.kind == region.kind {
                active.node = add(active.node, region.node);
            }
            continue;
        }
        combined.push(region);
    }
    let mut active: Vec<usize> = Vec::new();
    let mut entries = Vec::new();
    for (index, region) in combined.iter().enumerate() {
        active.retain(|&index| combined[index].end > region.start);
        if region.start == region.end {
            let skipped = index + 1 == combined.len() || region.kind == Kind::Skipped;
            let source = active.last().map_or(region, |&index| &combined[index]);
            if !skipped
                && region.kind != Kind::Gap
                && !matches!(source.kind, Kind::Skipped | Kind::Gap)
            {
                entries.push((region.start, source.node));
            }
        } else {
            if (index + 1 == combined.len() || region.start != combined[index + 1].start)
                && !matches!(region.kind, Kind::Skipped | Kind::Gap)
            {
                entries.push((region.start, region.node));
            }
            active.push(index);
        }
    }
    entries
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::coverage_runtime::FunctionCounters;

    #[test]
    fn a_git_revision_does_not_enter_the_source_filter() {
        assert_eq!(source_package_version("0.137.0"), "0.137.0");
        assert_eq!(source_package_version("0.137.0-6a84af5a0"), "0.137.0");
        assert_eq!(source_package_version("0.138.0-alpha"), "0.138.0-alpha");
        assert_eq!(source_package_version("0.138.0-012345678"), "0.138.0");
    }

    #[test]
    fn compiler_targets_include_frontend_and_native_emitters() {
        let filters = compiler_source_filters("0.137.0-6a84af5a0");
        let includes: Vec<_> = filters.iter().map(String::as_str).collect();
        for source in [
            "/registry/cranelift-codegen-0.137.0/src/isa/aarch64/inst/emit.rs",
            "/registry/cranelift-codegen-0.137.0/src/isa/x64/inst/emit.rs",
            "/registry/cranelift-codegen-0.137.0/src/opts.rs",
            "/registry/cranelift-frontend-0.137.0/src/switch.rs",
        ] {
            assert!(includes.iter().any(|include| source.contains(*include)));
            assert!(!relative_name(source, &includes).starts_with('/'));
        }
        assert_eq!(
            relative_name(
                "/registry/cranelift-codegen-0.137.0/src/isa/x64/inst/emit.rs",
                &includes
            ),
            "src/isa/x64/inst/emit.rs"
        );
        assert_eq!(
            relative_name(
                "/registry/cranelift-frontend-0.137.0/src/switch.rs",
                &includes
            ),
            "cranelift-frontend-0.137.0/src/switch.rs"
        );
        assert!(!includes.iter().any(|include| {
            "/registry/cranelift-frontend-0.137.0/src/lib.rs".contains(*include)
        }));
    }

    #[test]
    fn source_target_changes_invalidate_mapping_and_feedback_identity() {
        let original = fixture();
        let snapshot = Snapshot {
            version: 11,
            functions: Vec::new(),
        };
        let hits = original.evaluate(&snapshot).unwrap();
        let mut changed = fixture();
        changed.includes.push("frontend-switch".to_owned());
        assert!(changed.validate().is_err());
        changed.identity = changed.compute_identity().unwrap();
        changed.validate().unwrap();
        assert_ne!(changed.identity, original.identity);
        assert!(changed.validate_hits(&hits).is_err());
    }

    fn region(start: Location, end: Location, kind: Kind, node: usize) -> PlanRegion {
        PlanRegion {
            start,
            end,
            kind,
            node,
        }
    }

    fn fixture() -> CoverageMap {
        let mut map = CoverageMap {
            binary_hash: "ab".repeat(32),
            includes: vec!["fixture".to_owned()],
            profile_version: 11,
            functions: vec![Function {
                name: 1,
                hash: 2,
                counters: 2,
            }],
            nodes: vec![
                Node::Zero,
                Node::Counter {
                    function: 0,
                    index: 0,
                },
                Node::Counter {
                    function: 0,
                    index: 1,
                },
                Node::Subtract(1, 2),
            ],
            files: vec!["/fixture.rs".to_owned()],
            dynamic_files: Vec::new(),
            entries: vec![Entry {
                file: 0,
                location: (1, 1),
                alternatives: vec![3],
            }],
            identity: [0; 32],
        };
        map.identity = map.compute_identity().unwrap();
        map
    }

    #[test]
    fn signed_subtraction_and_zero_counts_match_llvm_storage() {
        let map = fixture();
        let snapshot = |counts| Snapshot {
            version: 11,
            functions: vec![FunctionCounters {
                name_hash: 1,
                func_hash: 2,
                counters: counts,
            }],
        };
        assert_eq!(map.evaluate(&snapshot(vec![3, 3])).unwrap().count(), 0);
        assert_eq!(map.evaluate(&snapshot(vec![1, 2])).unwrap().count(), 1);
        assert_eq!(map.evaluate(&snapshot(vec![2, 1])).unwrap().count(), 1);
        assert_eq!(
            map.evaluate(&Snapshot {
                version: 11,
                functions: vec![]
            })
            .unwrap()
            .count(),
            0
        );
    }

    #[test]
    fn coincident_instantiations_sum_before_hit_detection() {
        let mut nodes = vec![Node::Zero, Node::Zero, Node::Zero];
        let entries = plan_entries(
            vec![
                region((1, 1), (3, 1), Kind::Code, 1),
                region((1, 1), (3, 1), Kind::Code, 2),
                region((1, 1), (3, 1), Kind::Expansion, 1),
            ],
            &mut nodes,
        );
        assert_eq!(entries, vec![((1, 1), 3)]);
        assert!(matches!(nodes[3], Node::Add(1, 2) | Node::Add(2, 1)));
    }

    #[test]
    fn nested_and_zero_length_regions_use_llvm_entry_rules() {
        let mut nodes = vec![Node::Zero; 4];
        let entries = plan_entries(
            vec![
                region((1, 1), (9, 1), Kind::Code, 1),
                region((1, 1), (5, 1), Kind::Expansion, 2),
                region((2, 1), (2, 1), Kind::Code, 3),
                region((3, 1), (4, 1), Kind::Gap, 3),
                region((5, 1), (6, 1), Kind::Skipped, 3),
                region((7, 1), (7, 1), Kind::Code, 3),
                region((8, 1), (8, 1), Kind::Code, 3),
            ],
            &mut nodes,
        );
        assert_eq!(entries, vec![((1, 1), 2), ((2, 1), 2), ((7, 1), 1)]);
    }

    #[test]
    fn feedback_identity_dimensions_and_corruption_fail() {
        let map = fixture();
        let hits = map
            .evaluate(&Snapshot {
                version: 11,
                functions: vec![],
            })
            .unwrap();
        let mut union = HitSet::default();
        union.extend(hits.clone()).unwrap();
        assert_eq!(union, hits);
        assert_eq!(hits.difference(&HitSet::default()).unwrap(), hits);
        let mut other = hits.clone();
        other.identity = Some([7; 32]);
        assert!(map.validate_hits(&other).is_err());
        assert!(union.extend(other).is_err());
        let mut invalid = hits.clone();
        invalid.words[0] = 2;
        assert!(map.validate_hits(&invalid).is_err());
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("hits.bin");
        hits.write(&path).unwrap();
        assert_eq!(HitSet::read(&path).unwrap(), hits);
        let mut bytes = fs::read(&path).unwrap();
        bytes[48] ^= 1;
        fs::write(&path, bytes).unwrap();
        assert!(HitSet::read(&path).is_err());
        hits.write(&path).unwrap();
        let mut bytes = fs::read(&path).unwrap();
        bytes[..8].copy_from_slice(b"CLCHIT03");
        fs::write(&path, bytes).unwrap();
        assert!(HitSet::read(&path).is_err());
    }

    #[test]
    fn cache_validates_expression_order_and_integrity() {
        let map = fixture();
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("map.bin");
        map.write(&path).unwrap();
        assert_eq!(
            CoverageMap::read(&path).unwrap().binary_hash(),
            map.binary_hash()
        );
        let mut bytes = fs::read(&path).unwrap();
        bytes[48] ^= 1;
        fs::write(&path, bytes).unwrap();
        assert!(CoverageMap::read(&path).is_err());
        map.write(&path).unwrap();
        let mut bytes = fs::read(&path).unwrap();
        bytes[..8].copy_from_slice(b"CLCMAP03");
        fs::write(&path, bytes).unwrap();
        assert!(CoverageMap::read(&path).is_err());
        let mut bad = fixture();
        bad.nodes[3] = Node::Add(3, 1);
        bad.identity = bad.compute_identity().unwrap();
        assert!(bad.validate().is_err());
        let mut bad = fixture();
        bad.entries[0].file = 1;
        bad.identity = bad.compute_identity().unwrap();
        assert!(bad.validate().is_err());
    }

    #[test]
    fn malformed_mapping_lengths_indices_and_cycles_fail() {
        assert!(Cursor::new(&[128]).leb().is_err());
        assert!(Cursor::new(&[255; 10]).leb().is_err());
        assert!(Cursor::new(&[3, 1]).string().is_err());
        assert!(read_record(1, 2, &[1, 1, 0, 0], &["a.rs".to_owned()]).is_err());
        assert!(read_record(1, 2, &[1, 0, 0, 1, 1, 1, 1, 0, 0], &["a.rs".to_owned()]).is_err());
        let mut record = Record {
            name: 1,
            hash: 2,
            files: vec!["a.rs".to_owned()],
            expressions: vec![Expression {
                add: true,
                left: Counter::Expression(0),
                right: Counter::Zero,
            }],
            regions: vec![],
        };
        assert!(compile_expressions(&record, Some(0), &mut fixture()).is_err());
        record.expressions[0].left = Counter::Value(2);
        assert!(compile_expressions(&record, Some(0), &mut fixture()).is_err());
        assert!(read_filename_tables(&[0; 16]).is_err());
        assert!(read_records(&[0; 27], &HashMap::new()).is_err());
    }

    #[test]
    fn nested_expansion_counts_follow_the_first_expanded_region() {
        let mut regions = vec![
            Region {
                file: 0,
                expanded: Some(1),
                kind: Kind::Expansion,
                start: (1, 1),
                end: (1, 2),
                count: Counter::Zero,
                false_count: Counter::Zero,
            },
            Region {
                file: 1,
                expanded: Some(2),
                kind: Kind::Expansion,
                start: (1, 1),
                end: (1, 2),
                count: Counter::Zero,
                false_count: Counter::Zero,
            },
            Region {
                file: 2,
                expanded: None,
                kind: Kind::Code,
                start: (1, 1),
                end: (1, 2),
                count: Counter::Value(1),
                false_count: Counter::Zero,
            },
        ];
        resolve_expansions(&mut regions, 3).unwrap();
        assert_eq!(regions[0].count, Counter::Value(1));
        assert_eq!(regions[1].count, Counter::Value(1));
        regions[2].expanded = Some(0);
        assert!(resolve_expansions(&mut regions, 3).is_err());
    }

    #[test]
    fn snapshot_schema_and_versions_are_strict() {
        let map = fixture();
        for snapshot in [
            Snapshot {
                version: 10,
                functions: vec![],
            },
            Snapshot {
                version: 11,
                functions: vec![FunctionCounters {
                    name_hash: 1,
                    func_hash: 2,
                    counters: vec![1],
                }],
            },
            Snapshot {
                version: 11,
                functions: vec![FunctionCounters {
                    name_hash: 3,
                    func_hash: 2,
                    counters: vec![1, 2],
                }],
            },
        ] {
            assert!(map.evaluate(&snapshot).is_err());
        }
    }

    #[test]
    fn count_changes_and_foreign_functions_do_not_create_source_entries() {
        let mut map = fixture();
        map.functions.push(Function {
            name: 3,
            hash: 4,
            counters: 1,
        });
        map.identity = map.compute_identity().unwrap();
        let snapshot = |selected, foreign| Snapshot {
            version: 11,
            functions: vec![
                FunctionCounters {
                    name_hash: 1,
                    func_hash: 2,
                    counters: vec![selected, 0],
                },
                FunctionCounters {
                    name_hash: 3,
                    func_hash: 4,
                    counters: vec![foreign],
                },
            ],
        };
        let first = map.evaluate(&snapshot(1, 0)).unwrap();
        let later = map.evaluate(&snapshot(100, 200)).unwrap();
        assert_eq!(later.difference(&first).unwrap().count(), 0);
        let foreign_only = map.evaluate(&snapshot(0, 200)).unwrap();
        assert_eq!(foreign_only.count(), 0);
        assert!(map.entries(&foreign_only).unwrap().is_empty());
        let mut union = HitSet::default();
        union.extend(foreign_only).unwrap();
        union.extend(first.clone()).unwrap();
        assert_eq!(union, first);
        assert_eq!(
            map.entries(&union).unwrap()["/fixture.rs"],
            BTreeSet::from([(1, 1)])
        );
    }

    #[test]
    fn dense_union_and_difference_span_word_boundaries() {
        let first = HitSet {
            identity: Some([1; 32]),
            dimension: 130,
            words: vec![1, 1, 1],
        };
        let second = HitSet {
            identity: Some([1; 32]),
            dimension: 130,
            words: vec![3, 2, 2],
        };
        assert_eq!(second.difference(&first).unwrap().count(), 3);
        let mut union = first;
        union.extend(second).unwrap();
        assert_eq!(union.words, vec![3, 3, 3]);
        assert_eq!(union.count(), 6);
    }

    #[test]
    fn live_zero_region_records_change_geometry_without_false_hits() {
        let mut map = fixture();
        map.functions.push(Function {
            name: 3,
            hash: 4,
            counters: 1,
        });
        map.entries = (1..=3)
            .map(|line| Entry {
                file: 0,
                location: (line, 1),
                alternatives: vec![],
            })
            .collect();
        map.dynamic_files = vec![DynamicFile {
            file: 0,
            regions: vec![
                ConditionalRegion {
                    region: region((1, 1), (4, 1), Kind::Code, 1),
                    omit_if_active: None,
                    require_active: vec![],
                },
                ConditionalRegion {
                    region: region((2, 1), (2, 1), Kind::Code, 0),
                    omit_if_active: Some(1),
                    require_active: vec![],
                },
                ConditionalRegion {
                    region: region((3, 1), (4, 1), Kind::Code, 1),
                    omit_if_active: None,
                    require_active: vec![],
                },
            ],
        }];
        map.identity = map.compute_identity().unwrap();
        map.validate().unwrap();
        let snapshot = |dummy| Snapshot {
            version: 11,
            functions: vec![
                FunctionCounters {
                    name_hash: 1,
                    func_hash: 2,
                    counters: vec![1, 0],
                },
                FunctionCounters {
                    name_hash: 3,
                    func_hash: 4,
                    counters: vec![dummy],
                },
            ],
        };
        assert_eq!(map.evaluate(&snapshot(0)).unwrap().count(), 3);
        assert_eq!(map.evaluate(&snapshot(1)).unwrap().count(), 2);
    }

    #[test]
    fn binary_identity_rejects_a_different_image() {
        let mut map = fixture();
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("image");
        fs::write(&path, b"first image").unwrap();
        map.binary_hash = hex(blake3::hash(b"first image").as_bytes());
        map.verify_binary(&path).unwrap();
        fs::write(&path, b"other image").unwrap();
        assert!(map.verify_binary(&path).is_err());
    }
}
