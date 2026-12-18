//! Direct LLVM format-11 counters for isolated replay processes.

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize, ser::SerializeStruct};
use std::{collections::BTreeMap, sync::Mutex, time::Instant};

pub const PROFILE_VERSION: u64 = 11;
type Identity = (u64, u64);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FunctionCounters {
    pub name_hash: u64,
    pub func_hash: u64,
    pub counters: Vec<u64>,
}

impl FunctionCounters {
    fn identity(&self) -> Identity {
        (self.name_hash, self.func_hash)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Snapshot {
    pub version: u64,
    pub functions: Vec<FunctionCounters>,
}

impl Snapshot {
    /// Read live counters. Each read is atomic, but the snapshot can span updates.
    pub fn capture() -> Result<Self> {
        live::capture()
    }

    fn index(&self) -> Result<BTreeMap<Identity, usize>> {
        ensure!(
            self.version == PROFILE_VERSION,
            "Unsupported LLVM profile ABI version {:#x}. Expected format {PROFILE_VERSION} without variant flags",
            self.version
        );
        let mut index = BTreeMap::new();
        for (position, function) in self.functions.iter().enumerate() {
            ensure!(
                !function.counters.is_empty(),
                "An LLVM function has no counters"
            );
            ensure!(
                index.insert(function.identity(), position).is_none(),
                "Duplicate LLVM counter identity {:x}:{:x}",
                function.name_hash,
                function.func_hash
            );
        }
        Ok(index)
    }

    /// Add numeric counts. An error leaves the destination unchanged.
    pub fn merge(&mut self, other: Self) -> Result<()> {
        let index = self.index()?;
        other.index()?;
        for function in &other.functions {
            if let Some(&position) = index.get(&function.identity()) {
                let existing = &self.functions[position];
                ensure!(
                    existing.counters.len() == function.counters.len(),
                    "LLVM counter lengths differ for {:x}:{:x}",
                    function.name_hash,
                    function.func_hash
                );
                for (left, right) in existing.counters.iter().zip(&function.counters) {
                    ensure!(
                        left.checked_add(*right).is_some(),
                        "LLVM counter sum overflow"
                    );
                }
            }
        }
        for function in other.functions {
            if let Some(&position) = index.get(&function.identity()) {
                for (left, right) in self.functions[position]
                    .counters
                    .iter_mut()
                    .zip(function.counters)
                {
                    *left += right;
                }
            } else {
                self.functions.push(function);
            }
        }
        self.functions
            .sort_unstable_by_key(FunctionCounters::identity);
        Ok(())
    }
}

/// Engine, capture, decode, and merge intervals are separate.
/// Encoding includes writer calls during snapshot serialization, but excludes timing fields.
/// Worker encoding excludes the final buffered flush.
/// Capture intervals include the profile layout and writer setup.
#[derive(Default, Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CounterTimings {
    pub worker_engine_ns: u64,
    pub worker_capture_ns: u64,
    pub worker_encode_ns: u64,
    pub worker_decode_ns: u64,
    pub merge_ns: u64,
    pub parent_capture_ns: u64,
    pub parent_encode_ns: u64,
    pub worker_payload_bytes: u64,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CollectedCounters {
    pub snapshot: Snapshot,
    pub timings: CounterTimings,
}

impl Serialize for CollectedCounters {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut report = serializer.serialize_struct("CollectedCounters", 2)?;
        let start = Instant::now();
        report.serialize_field("snapshot", &self.snapshot)?;
        let mut timings = self.timings.clone();
        // This interval includes snapshot output, but excludes the timing fields.
        timings.parent_encode_ns = elapsed_ns(start);
        report.serialize_field("timings", &timings)?;
        report.end()
    }
}

fn elapsed_ns(start: Instant) -> u64 {
    start.elapsed().as_nanos().min(u64::MAX as u128) as u64
}

static COLLECTION: Mutex<Option<CollectedCounters>> = Mutex::new(None);

/// Start one replay and disable the LLVM exit-time profile writer.
///
/// # Safety
/// No LLVM raw profile writer or reset may run during this call. In particular,
/// the process must not start exit handlers until the call returns.
pub unsafe fn begin_collection() -> Result<()> {
    let start = Instant::now();
    // SAFETY: The caller excludes raw profile writes and resets during this call.
    unsafe { prepare_worker()? };
    let mut collection = COLLECTION
        .lock()
        .map_err(|_| anyhow::anyhow!("The counter collection lock failed"))?;
    ensure!(
        collection.is_none(),
        "A counter collection is already active"
    );
    *collection = Some(CollectedCounters {
        snapshot: Snapshot {
            version: PROFILE_VERSION,
            functions: Vec::new(),
        },
        timings: CounterTimings {
            parent_capture_ns: elapsed_ns(start),
            ..CounterTimings::default()
        },
    });
    Ok(())
}

pub fn is_collecting() -> bool {
    COLLECTION
        .lock()
        .map(|collection| collection.is_some())
        .unwrap_or(false)
}

/// Validate worker evidence against this image before its numeric merge.
pub fn record(snapshot: Snapshot, timings: CounterTimings) -> Result<()> {
    let mut collection = COLLECTION
        .lock()
        .map_err(|_| anyhow::anyhow!("The counter collection lock failed"))?;
    let accumulator = collection
        .as_mut()
        .context("No counter collection is active")?;
    let start = Instant::now();
    live::validate(&snapshot)?;
    accumulator.snapshot.merge(snapshot)?;
    let merge_ns = elapsed_ns(start);
    let total = &mut accumulator.timings;
    total.worker_engine_ns = total
        .worker_engine_ns
        .saturating_add(timings.worker_engine_ns);
    total.worker_capture_ns = total
        .worker_capture_ns
        .saturating_add(timings.worker_capture_ns);
    total.worker_encode_ns = total
        .worker_encode_ns
        .saturating_add(timings.worker_encode_ns);
    total.worker_decode_ns = total
        .worker_decode_ns
        .saturating_add(timings.worker_decode_ns);
    total.worker_payload_bytes = total
        .worker_payload_bytes
        .saturating_add(timings.worker_payload_bytes);
    // Validation and numeric merge share this interval. Engine time is separate.
    total.merge_ns = total.merge_ns.saturating_add(merge_ns);
    Ok(())
}

pub fn finish_collection() -> Result<CollectedCounters> {
    let mut collected = COLLECTION
        .lock()
        .map_err(|_| anyhow::anyhow!("The counter collection lock failed"))?
        .take()
        .context("No counter collection is active")?;
    let start = Instant::now();
    let parent = Snapshot::capture()?;
    collected.timings.parent_capture_ns = collected
        .timings
        .parent_capture_ns
        .saturating_add(elapsed_ns(start));
    let start = Instant::now();
    collected.snapshot.merge(parent)?;
    collected.timings.merge_ns = collected.timings.merge_ns.saturating_add(elapsed_ns(start));
    Ok(collected)
}

/// Disable raw profile files before the worker executes its engine.
///
/// # Safety
/// No LLVM raw profile writer or reset may run during this call. In particular,
/// the process must not start exit handlers until the call returns.
pub unsafe fn prepare_worker() -> Result<()> {
    // SAFETY: The caller excludes raw profile writes and resets during this call.
    unsafe { live::prepare() }
}

#[cfg(not(coverage))]
mod live {
    use super::*;

    fn unavailable<T>() -> Result<T> {
        anyhow::bail!(
            "Live LLVM counters need a binary built with cfg(coverage) and LLVM coverage instrumentation"
        )
    }

    pub(super) fn capture() -> Result<Snapshot> {
        unavailable()
    }
    pub(super) unsafe fn prepare() -> Result<()> {
        unavailable()
    }
    pub(super) fn validate(_: &Snapshot) -> Result<()> {
        unavailable()
    }
}

#[cfg(coverage)]
mod live {
    use super::*;
    use std::{
        mem::{align_of, size_of},
        sync::{
            LazyLock, Once,
            atomic::{AtomicU64, Ordering},
        },
    };

    // LLVM 23.1.1 InstrProfData.inc. IntPtrT has pointer width.
    #[repr(C, align(8))]
    struct ProfileData {
        name_hash: u64,
        func_hash: u64,
        counter_ptr: isize,
        uniform_counter_ptr: isize,
        bitmap_ptr: isize,
        function_pointer: usize,
        values: usize,
        num_counters: u32,
        num_value_sites: [u16; 3],
        offload_device_wave_size: u16,
        num_bitmap_bytes: u32,
    }

    // SAFETY: These declarations match the C entry points in compiler-rt's
    // InstrProfiling.h for the LLVM runtime that rustc links with coverage.
    unsafe extern "C" {
        fn __llvm_profile_get_version() -> u64;
        fn __llvm_profile_set_dumped();
        fn __llvm_profile_is_continuous_mode_enabled() -> i32;
        fn __llvm_profile_begin_data() -> *const ProfileData;
        fn __llvm_profile_end_data() -> *const ProfileData;
        fn __llvm_profile_begin_counters() -> *const u8;
        fn __llvm_profile_end_counters() -> *const u8;
        fn __llvm_profile_counter_entry_size() -> usize;
        fn __llvm_profile_get_num_data(begin: *const ProfileData, end: *const ProfileData) -> u64;
    }

    struct Record {
        identity: Identity,
        offset: usize,
        count: usize,
    }

    // Cache record offsets and get a fresh section pointer from the runtime at capture.
    struct Layout {
        records: Vec<Record>,
        counts: BTreeMap<Identity, usize>,
    }

    static LAYOUT: LazyLock<std::result::Result<Layout, String>> =
        LazyLock::new(|| read_layout().map_err(|error| format!("{error:#}")));

    fn layout() -> Result<&'static Layout> {
        LAYOUT.as_ref().map_err(|error| anyhow::anyhow!("{error}"))
    }

    fn section(begin: usize, end: usize, alignment: usize, stride: usize) -> Result<usize> {
        ensure!(
            begin != 0 && end >= begin,
            "Invalid LLVM profile section bounds"
        );
        ensure!(
            begin % alignment == 0 && end % alignment == 0,
            "Unaligned LLVM profile section"
        );
        let length = end - begin;
        ensure!(
            length <= isize::MAX as usize && length % stride == 0,
            "Invalid LLVM profile section length"
        );
        Ok(length)
    }

    fn read_layout() -> Result<Layout> {
        ensure!(
            cfg!(target_pointer_width = "64") && !cfg!(windows),
            "The LLVM format-11 counter reader needs a 64-bit Unix ABI"
        );
        ensure!(
            size_of::<ProfileData>() == 72,
            "Incompatible LLVM format-11 data layout"
        );
        // SAFETY: The linked profile runtime supplies these queries without caller inputs.
        let (version, begin, end, counters_begin, counters_end, counter_size, continuous) = unsafe {
            (
                __llvm_profile_get_version(),
                __llvm_profile_begin_data(),
                __llvm_profile_end_data(),
                __llvm_profile_begin_counters(),
                __llvm_profile_end_counters(),
                __llvm_profile_counter_entry_size(),
                __llvm_profile_is_continuous_mode_enabled(),
            )
        };
        ensure!(
            version == PROFILE_VERSION,
            "Unsupported LLVM profile ABI version {version:#x}. Expected format {PROFILE_VERSION} without variant flags"
        );
        ensure!(
            counter_size == size_of::<u64>(),
            "The LLVM profile ABI does not use numeric 64-bit counters"
        );
        ensure!(
            continuous == 0,
            "Continuous LLVM profile files are incompatible with direct counter collection"
        );
        let data_length = section(
            begin as usize,
            end as usize,
            align_of::<ProfileData>(),
            size_of::<ProfileData>(),
        )?;
        section(
            counters_begin.addr(),
            counters_end.addr(),
            align_of::<AtomicU64>(),
            size_of::<u64>(),
        )?;
        let count = data_length / size_of::<ProfileData>();
        ensure!(count > 0, "The LLVM profile data section is empty");
        // SAFETY: Both pointers come from the same live runtime data section, with
        // the start and end bounds checked above.
        let runtime_count = unsafe { __llvm_profile_get_num_data(begin, end) };
        ensure!(
            runtime_count == count as u64,
            "The LLVM runtime data stride differs from the format-11 ABI"
        );
        let mut records = Vec::with_capacity(count);
        let mut counts = BTreeMap::new();
        for position in 0..count {
            // SAFETY: position is in the validated section, which contains complete,
            // aligned format-11 records. Rust source coverage only updates counters.
            let (pointer, data) = unsafe {
                let pointer = begin.add(position);
                (pointer, &*pointer)
            };
            ensure!(
                data.uniform_counter_ptr == 0 && data.offload_device_wave_size == 0,
                "LLVM offload counters are not supported"
            );
            let count = data.num_counters as usize;
            ensure!(count > 0, "An LLVM profile record has no counters");
            let address = pointer
                .addr()
                .checked_add_signed(data.counter_ptr)
                .context("LLVM counter pointer overflow")?;
            let bytes = count
                .checked_mul(size_of::<u64>())
                .context("LLVM counter size overflow")?;
            let limit = address
                .checked_add(bytes)
                .context("LLVM counter range overflow")?;
            ensure!(
                address >= counters_begin.addr()
                    && limit <= counters_end.addr()
                    && address % align_of::<AtomicU64>() == 0,
                "LLVM counters exceed the live counter section"
            );
            let identity = (data.name_hash, data.func_hash);
            if let Some(previous) = counts.insert(identity, count) {
                ensure!(
                    previous == count,
                    "Duplicate LLVM functions have different counter lengths"
                );
            }
            records.push(Record {
                identity,
                offset: address - counters_begin.addr(),
                count,
            });
        }
        Ok(Layout { records, counts })
    }

    pub(super) unsafe fn prepare() -> Result<()> {
        static DUMPED: Once = Once::new();
        DUMPED.call_once(|| {
            // SAFETY: Once serializes our calls to this setter. The caller excludes
            // writes and resets from compiler-rt, including the exit-time writer.
            unsafe { __llvm_profile_set_dumped() };
        });
        layout()?;
        Ok(())
    }

    pub(super) fn validate(snapshot: &Snapshot) -> Result<()> {
        let layout = layout()?;
        for function in &snapshot.functions {
            let count = layout
                .counts
                .get(&function.identity())
                .context("Worker counters contain an unknown LLVM function identity")?;
            ensure!(
                *count == function.counters.len(),
                "Worker counter length differs from the live LLVM image"
            );
        }
        Ok(())
    }

    pub(super) fn capture() -> Result<Snapshot> {
        let layout = layout()?;
        // SAFETY: This query takes no input and returns the start of the same image
        // counter section that read_layout validated with continuous mode disabled.
        let counters = unsafe { __llvm_profile_begin_counters() };
        let mut functions: BTreeMap<Identity, Vec<u64>> = BTreeMap::new();
        for record in &layout.records {
            let pointer = counters.wrapping_add(record.offset).cast_mut().cast::<u64>();
            let mut values = Vec::new();
            for index in 0..record.count {
                // SAFETY: read_layout checked alignment and the full range of initialized
                // counters. Rust's -C instrument-coverage uses same-width atomic increments
                // (rust-lang/rust#111469). Replay does not reset or merge raw counters.
                let value =
                    unsafe { AtomicU64::from_ptr(pointer.add(index)) }.load(Ordering::Relaxed);
                if value != 0 || !values.is_empty() {
                    if values.is_empty() {
                        values.reserve_exact(record.count);
                        values.resize(index, 0);
                    }
                    values.push(value);
                }
            }
            if values.is_empty() {
                continue;
            }
            if let Some(existing) = functions.get_mut(&record.identity) {
                for (left, right) in existing.iter_mut().zip(values) {
                    *left = left
                        .checked_add(right)
                        .context("LLVM counter sum overflow")?;
                }
            } else {
                functions.insert(record.identity, values);
            }
        }
        Ok(Snapshot {
            version: PROFILE_VERSION,
            functions: functions
                .into_iter()
                .map(|((name_hash, func_hash), counters)| FunctionCounters {
                    name_hash,
                    func_hash,
                    counters,
                })
                .collect(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn function(name_hash: u64, counters: &[u64]) -> FunctionCounters {
        FunctionCounters {
            name_hash,
            func_hash: 17,
            counters: counters.to_vec(),
        }
    }

    fn snapshot(functions: Vec<FunctionCounters>) -> Snapshot {
        Snapshot {
            version: PROFILE_VERSION,
            functions,
        }
    }

    #[test]
    fn merge_preserves_numeric_counts_and_zero_positions() {
        let mut result = snapshot(vec![function(1, &[7, 0, 3])]);
        result
            .merge(snapshot(vec![function(2, &[9]), function(1, &[2, 5, 0])]))
            .unwrap();
        assert_eq!(
            result,
            snapshot(vec![function(1, &[9, 5, 3]), function(2, &[9])])
        );
    }

    #[test]
    fn merge_rejects_invalid_evidence_without_partial_changes() {
        let original = snapshot(vec![function(1, &[3]), function(2, &[u64::MAX])]);
        let invalid = [
            Snapshot {
                version: 10,
                functions: vec![],
            },
            Snapshot {
                version: 11 | (1 << 60),
                functions: vec![],
            },
            snapshot(vec![function(1, &[])]),
            snapshot(vec![function(1, &[1]), function(1, &[2])]),
            snapshot(vec![function(1, &[1, 2])]),
            snapshot(vec![function(1, &[1]), function(2, &[1])]),
        ];
        for incoming in invalid {
            let mut result = original.clone();
            assert!(result.merge(incoming).is_err());
            assert_eq!(result, original);
        }
    }

    #[test]
    fn merge_accepts_sparse_workers_and_parent() {
        let mut result = snapshot(Vec::new());
        for count in [2, 3, 5, 7, 11] {
            result
                .merge(snapshot(vec![function(1, &[count, 0])]))
                .unwrap();
        }
        assert_eq!(result.functions[0].counters, [28, 0]);
    }

    #[cfg(not(coverage))]
    #[test]
    fn normal_binary_rejects_live_collection() {
        assert!(Snapshot::capture().is_err());
        // SAFETY: This build has no linked coverage runtime to write or reset.
        unsafe {
            assert!(prepare_worker().is_err());
            assert!(begin_collection().is_err());
        }
        assert!(!is_collecting());
    }
}
