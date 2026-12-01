use super::{
    CampaignProgress, CampaignReport, CaseReport, CaseVerdict, Outcome, campaign_detail, write_json,
};
use anyhow::{Context, Result, ensure};
use serde::{
    Serialize, Serializer,
    ser::{Error as _, SerializeSeq},
};
use serde_json::value::RawValue;
use std::{
    fs::{self, File},
    io::{BufRead, BufReader, BufWriter, Write},
    path::{Path, PathBuf},
};

const RECORDS: &str = "campaign-cases.jsonl";
const CHECKPOINT: &str = "campaign-progress.json";
const FINAL: &str = "campaign.json";

// The run owns this directory. Readers use the published name, never the temporary file.
fn publish(out: &Path, name: &str, value: &impl Serialize) -> Result<()> {
    let path = out.join(name);
    let pending = path.with_extension("json.tmp");
    write_json(&pending, value)?;
    fs::rename(&pending, &path).with_context(|| format!("Publish {}", path.display()))
}

fn checkpoint(out: &Path, progress: &CampaignProgress) -> Result<()> {
    #[derive(Serialize)]
    struct Checkpoint<'a> {
        schema: u32,
        status: &'static str,
        #[serde(flatten)]
        counts: &'a CampaignProgress,
    }
    publish(
        out,
        CHECKPOINT,
        &Checkpoint {
            schema: 1,
            status: "partial",
            counts: progress,
        },
    )
}

pub(super) struct Journal<'a> {
    out: &'a Path,
    path: PathBuf,
    records: BufWriter<File>,
}

impl<'a> Journal<'a> {
    pub(super) fn create(out: &'a Path, progress: &CampaignProgress) -> Result<Self> {
        let path = out.join(RECORDS);
        let file = File::options()
            .append(true)
            .create_new(true)
            .open(&path)
            .with_context(|| format!("Create {}", path.display()))?;
        checkpoint(out, progress)?;
        Ok(Self {
            out,
            path,
            records: BufWriter::new(file),
        })
    }

    // r[impl campaigns.incremental_records] r[impl campaigns.report_publication]
    pub(super) fn commit(
        &mut self,
        case: &CaseReport,
        verdict: CaseVerdict<'_>,
        progress: &mut CampaignProgress,
    ) -> Result<()> {
        serde_json::to_writer(&mut self.records, &verdict.summary(case))
            .with_context(|| format!("Append case to {}", self.path.display()))?;
        self.records
            .write_all(b"\n")
            .and_then(|()| self.records.flush())
            .with_context(|| format!("Flush {}", self.path.display()))?;
        let mut next = *progress;
        next.record(verdict);
        checkpoint(self.out, &next)?;
        *progress = next;
        Ok(())
    }

    // r[impl campaigns.report_publication]
    pub(super) fn finish(self, report: &CampaignReport) -> Result<()> {
        let progress = &report.progress;
        ensure!(
            progress.completed_cases == progress.requested_cases as usize,
            "The campaign is incomplete"
        );
        #[derive(Serialize)]
        struct FinalReport<'a> {
            #[serde(flatten)]
            header: &'a CampaignReport,
            outcome: Outcome,
            #[serde(skip_serializing_if = "Option::is_none")]
            detail: Option<String>,
            results: CommittedCases<'a>,
        }
        let final_report = FinalReport {
            header: report,
            outcome: progress.outcome,
            detail: campaign_detail(
                progress.requested_cases,
                progress.passed_cases,
                progress.outcome,
            ),
            results: CommittedCases {
                path: &self.path,
                count: progress.completed_cases,
            },
        };
        publish(self.out, FINAL, &final_report)
    }
}

// Copy each encoded case into the array without a second object tree or a full result list.
struct CommittedCases<'a> {
    path: &'a Path,
    count: usize,
}

impl Serialize for CommittedCases<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let file = File::open(self.path).map_err(S::Error::custom)?;
        let mut reader = BufReader::new(file);
        let mut line = String::new();
        let mut results = serializer.serialize_seq(Some(self.count))?;
        for index in 0..self.count {
            line.clear();
            reader.read_line(&mut line).map_err(S::Error::custom)?;
            let case: &RawValue = serde_json::from_str(&line)
                .map_err(|error| S::Error::custom(format_args!("Read case {index}: {error}")))?;
            results.serialize_element(case)?;
        }
        results.end()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // r[verify campaigns.report_publication]
    #[test]
    fn checkpoint_write_failure_keeps_the_committed_prefix() {
        let root = tempfile::tempdir().unwrap();
        let out = root.path();
        let mut progress = CampaignProgress::new(2);
        let mut journal = Journal::create(out, &progress).unwrap();
        let mut case = CaseReport {
            schema: 1,
            seed: 7,
            expected: vec![],
            observations: vec![],
            compilations: Default::default(),
            semantic: None,
            isolation: None,
        };
        journal
            .commit(&case, case.verdict(), &mut progress)
            .unwrap();
        let previous = fs::read(out.join(CHECKPOINT)).unwrap();
        fs::create_dir(out.join("campaign-progress.json.tmp")).unwrap();
        case.seed = 8;
        assert!(
            journal
                .commit(&case, case.verdict(), &mut progress)
                .is_err()
        );
        assert_eq!(fs::read(out.join(CHECKPOINT)).unwrap(), previous);
        let checkpoint: serde_json::Value = serde_json::from_slice(&previous).unwrap();
        assert_eq!(checkpoint["completed_cases"], 1);
        assert_eq!(checkpoint["status"], "partial");
        assert!(checkpoint.get("outcome").is_none());
        let records = fs::read_to_string(out.join(RECORDS)).unwrap();
        let seeds: Vec<_> = records
            .lines()
            .map(|line| {
                serde_json::from_str::<serde_json::Value>(line).unwrap()["seed"]
                    .as_u64()
                    .unwrap()
            })
            .collect();
        assert_eq!(seeds, [7, 8]);
        assert!(!out.join(FINAL).exists());
    }
}
