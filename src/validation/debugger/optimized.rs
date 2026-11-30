//! Check live breakpoint hits before reading optimized local evidence.

use super::{
    Check, DecodedResult, FileIdentity, Frame, Local, SOURCE, expected_locals, function_matches,
};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Site {
    file: PathBuf,
    line: u32,
}

impl Site {
    fn matches(&self, source: &Path, line: u32) -> bool {
        self.file == source && self.line == line
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Resolution {
    id: u32,
    file_address: u64,
    inline_call_sites: Vec<Site>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Stop {
    id: u32,
    location_ids: Vec<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct FrameContext {
    module: PathBuf,
    inlined: bool,
    call_site: Option<Site>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Module {
    path: PathBuf,
    uuid: String,
    symbol_file: Option<PathBuf>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Status {
    Direct,
    InlineCallSite,
    UnboundHit,
    UnresolvedSource,
    AmbiguousSource,
    Match,
    WrongFrame,
    UnavailableLocal,
    IncorrectValue,
    WrongType,
    ControlRejected,
}

pub(super) fn wrong_value_or_type(check: &Check) -> bool {
    matches!(
        check.status,
        Some(Status::IncorrectValue | Status::WrongType)
    )
}

// A virtual callee identifies its caller, not the callee's local scope.
// Do not search past the first physical frame for the stopped function.
fn marker_frame(
    frames: &[Frame],
    source: &Path,
    line: u32,
    executable: &Path,
) -> Result<(usize, Status), Status> {
    let mut matched = None;
    let mut caller_site = None;
    for (index, frame) in frames.iter().enumerate() {
        let context = frame.context.as_ref().ok_or(Status::UnresolvedSource)?;
        if frame.index != index || context.module != executable {
            return Err(Status::UnresolvedSource);
        }
        if function_matches(&frame.function, "debugger_fixture::debug_inner") {
            let direct = frame.file == source && frame.line == line;
            if direct || caller_site.is_some_and(|site: &Site| site.matches(source, line)) {
                let status = if direct {
                    Status::Direct
                } else {
                    Status::InlineCallSite
                };
                if matched.replace((index, status)).is_some() {
                    return Err(Status::AmbiguousSource);
                }
            }
        }
        if !context.inlined {
            break;
        }
        caller_site = context.call_site.as_ref();
    }
    matched.ok_or(Status::UnresolvedSource)
}

fn local_check(
    name: &str,
    expected: i64,
    local: Option<&Local>,
    frame: usize,
    index: usize,
) -> Check {
    let status = match local {
        None => Status::UnavailableLocal,
        Some(v) if v.frame != Some(frame) => Status::WrongFrame,
        Some(v) if v.error.is_some() || v.value.is_none() => Status::UnavailableLocal,
        Some(v) if !v.signed_integer || v.byte_size != 8 || v.type_name.is_empty() => {
            Status::WrongType
        }
        Some(v) if v.value != Some(expected) => Status::IncorrectValue,
        Some(_) => Status::Match,
    };
    Check {
        name: format!("breakpoint-{index}-local-{name}"),
        expected: format!("i64 {expected}"),
        observed: format!("{local:?}"),
        passed: status == Status::Match,
        status: Some(status),
        frame: Some(frame),
    }
}

// r[impl debug_locations.attribution]
// r[impl debug_locations.locals]
pub(super) fn check_stops(
    checks: &mut Vec<Check>,
    decoded: &DecodedResult,
    source: &Path,
    lines: &[u32; 2],
    executable: &Path,
    info: &FileIdentity,
) {
    let module_matches = decoded.module.as_ref().is_some_and(|m| {
        m.path == executable
            && (m.symbol_file.as_deref() == Some(&info.path)
                || (m.symbol_file.is_none() && info.path == executable))
    });
    checks.push(Check {
        name: "optimized-module".into(),
        passed: module_matches,
        expected: format!("{} with {}", executable.display(), info.path.display()),
        observed: format!("{:?}", decoded.module),
        status: None,
        frame: None,
    });
    // A missing second stop does not invalidate a confirmed first stop.
    if decoded.observations.len() > lines.len()
        || checks
            .iter()
            .any(|check| !check.passed && check.name != "observation-count")
    {
        return;
    }
    let mut previous = 0;
    for (index, &line) in lines.iter().enumerate() {
        let bp = &decoded.breakpoints[index];
        let Some(obs) = decoded.observations.get(index) else {
            checks.push(Check {
                name: format!("breakpoint-{index}-attribution"),
                passed: false,
                expected: format!("{}:{line}", source.display()),
                observed: "No live hit".into(),
                status: Some(Status::UnboundHit),
                frame: None,
            });
            break;
        };
        let hit = obs.stop.as_ref().filter(|stop| {
            let [location] = stop.location_ids.as_slice() else {
                return false;
            };
            stop.id > previous
                && *location != 0
                && bp.index == index
                && bp
                    .requested
                    .as_ref()
                    .is_some_and(|site| site.matches(source, line))
                && bp
                    .locations
                    .iter()
                    .filter(|loc| loc.resolution.as_ref().is_some_and(|r| r.id == *location))
                    .count()
                    == 1
                && obs.index == index
                && obs.breakpoint_id == bp.id
                && obs.hit_breakpoint_ids == [bp.id]
                && obs.state == "stopped"
                && obs.stop_reason == "breakpoint"
                && obs.hits == 1
        });
        let binding = hit
            .ok_or(Status::UnboundHit)
            .and_then(|_| marker_frame(&obs.frames, source, line, executable));
        let (frame, status) = match binding {
            Ok((i, status)) => (Some(i), status),
            Err(status) => (None, status),
        };
        checks.push(Check {
            name: format!("breakpoint-{index}-attribution"),
            passed: frame.is_some(),
            expected: format!("{}:{line}", source.display()),
            observed: format!("{status:?} at stop {:?}", obs.stop),
            status: Some(status),
            frame,
        });
        let Some(hit) = hit else { break };
        previous = hit.id;
        let Some(inner) = frame else { continue };
        let outer = obs.frames.get(inner + 1).filter(|f| {
            f.index == inner + 1
                && f.file == source
                && (1..=SOURCE.lines().count() as u32).contains(&f.line)
                && f.context.as_ref().is_some_and(|c| c.module == executable)
                && function_matches(&f.function, "debugger_fixture::debug_outer")
        });
        for (name, value) in expected_locals(index) {
            let owner = if name == "outer_seed" {
                outer.map(|f| f.index)
            } else {
                Some(inner)
            };
            let check = match owner {
                Some(owner) => local_check(name, value, obs.locals.get(name), owner, index),
                None => Check {
                    name: format!("breakpoint-{index}-local-{name}"),
                    passed: false,
                    expected: "The fixture caller frame".into(),
                    observed: "No bound caller frame".into(),
                    status: Some(Status::WrongFrame),
                    frame: None,
                },
            };
            checks.push(check);
        }
        if index == 1 && checks.iter().all(|c| c.passed) {
            // Score the identical live stop again. Change only the expected second scalar.
            let stale = local_check("scalar", -37, obs.locals.get("scalar"), inner, index);
            checks.push(Check {
                name: "stale-second-scalar-control".into(),
                passed: stale.status == Some(Status::IncorrectValue),
                expected: "Reject stale i64 -37".into(),
                observed: stale.observed,
                status: Some(Status::ControlRejected),
                frame: Some(inner),
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXE: &str = "/fixture/debugger_fixture";
    const SOURCE_PATH: &str = "/fixture/debugger_fixture.rs";

    fn records(inline: bool) -> DecodedResult {
        let mut decoded = super::super::tests::observations();
        decoded.module = Some(Module {
            path: EXE.into(),
            uuid: "fixture".into(),
            symbol_file: None,
        });
        for (index, line) in [11, 14].into_iter().enumerate() {
            let site = Site {
                file: SOURCE_PATH.into(),
                line,
            };
            let bp = &mut decoded.breakpoints[index];
            bp.requested = Some(site.clone());
            let loc = &mut bp.locations[0];
            loc.resolution = Some(Resolution {
                id: 1,
                file_address: 100 + index as u64,
                inline_call_sites: vec![],
            });
            let obs = &mut decoded.observations[index];
            obs.stop = Some(Stop {
                id: index as u32 + 1,
                location_ids: vec![1],
            });
            for f in &mut obs.frames {
                f.context = Some(FrameContext {
                    module: EXE.into(),
                    inlined: false,
                    call_site: None,
                });
            }
            if inline {
                // Both static addresses map to the library. Only the live inline call site binds the caller.
                loc.file = "/library/hint.rs".into();
                loc.line = 491;
                obs.frames[0].line = 0;
                obs.frames.insert(
                    0,
                    Frame {
                        index: 0,
                        function: "core::hint::black_box".into(),
                        file: loc.file.clone(),
                        line: loc.line,
                        context: Some(FrameContext {
                            module: EXE.into(),
                            inlined: true,
                            call_site: Some(site),
                        }),
                    },
                );
                for (i, frame) in obs.frames.iter_mut().enumerate() {
                    frame.index = i;
                }
            }
            for (name, local) in &mut obs.locals {
                local.frame = Some(usize::from(inline) + usize::from(name == "outer_seed"));
            }
        }
        decoded
    }

    fn check(decoded: &DecodedResult) -> Vec<Check> {
        super::super::validate(
            decoded,
            Path::new(SOURCE_PATH),
            &[11, 14],
            "aarch64-apple-darwin",
            Path::new(EXE),
            &decoded.executable.as_ref().unwrap().sha256,
            Some(&FileIdentity {
                path: EXE.into(),
                blake3: String::new(),
            }),
        )
    }

    // r[verify debug_locations.attribution]
    #[test]
    fn direct_and_inline_hits_bind_the_caller_not_the_library_local() {
        for inline in [false, true] {
            let mut decoded = records(inline);
            let checks = check(&decoded);
            assert!(checks.iter().all(|c| c.passed));
            let marker = checks
                .iter()
                .find(|c| c.name == "breakpoint-1-attribution")
                .unwrap();
            assert_eq!(
                marker.status,
                Some(if inline {
                    Status::InlineCallSite
                } else {
                    Status::Direct
                })
            );
            assert_eq!(marker.frame, Some(usize::from(inline)));
            assert!(
                checks
                    .iter()
                    .any(|c| c.name == "stale-second-scalar-control" && c.passed)
            );
            decoded.observations[1]
                .locals
                .get_mut("scalar")
                .unwrap()
                .frame = Some(7);
            assert!(
                check(&decoded)
                    .iter()
                    .any(|c| c.status == Some(Status::WrongFrame) && !c.passed)
            );
        }
    }

    #[test]
    fn ambiguous_absent_or_repeated_stops_do_not_score_values() {
        for (case, status) in [
            ("absent", Status::UnresolvedSource),
            ("ambiguous", Status::AmbiguousSource),
            ("repeat", Status::UnboundHit),
            ("shared", Status::UnboundHit),
        ] {
            let mut decoded = records(true);
            let obs = &mut decoded.observations[1];
            match case {
                "absent" => obs.frames[0].context.as_mut().unwrap().call_site = None,
                "ambiguous" => {
                    obs.frames[0].function = obs.frames[1].function.clone();
                    obs.frames[0].file = SOURCE_PATH.into();
                    obs.frames[0].line = 14;
                }
                "repeat" => obs.stop.as_mut().unwrap().id = 1,
                _ => obs.hit_breakpoint_ids.push(1),
            }
            let checks = check(&decoded);
            assert!(
                checks.iter().any(|c| c.status == Some(status) && !c.passed),
                "{case}"
            );
            assert!(
                !checks
                    .iter()
                    .any(|c| c.name.starts_with("breakpoint-1-local")),
                "{case}"
            );
        }
    }

    // r[verify debug_locations.locals]
    #[test]
    fn unreadable_and_incorrect_scalars_have_distinct_frame_bound_verdicts() {
        for (observed, status) in [
            (None, Status::UnavailableLocal),
            (Some(-37), Status::IncorrectValue),
        ] {
            let mut decoded = records(true);
            decoded.observations[1]
                .locals
                .get_mut("scalar")
                .unwrap()
                .value = observed;
            let failures: Vec<_> = check(&decoded).into_iter().filter(|c| !c.passed).collect();
            assert_eq!(failures.len(), 1);
            let c = &failures[0];
            assert_eq!(
                (&*c.name, &*c.expected, c.frame, c.status),
                (
                    "breakpoint-1-local-scalar",
                    "i64 -32",
                    Some(1),
                    Some(status)
                )
            );
            assert_eq!(wrong_value_or_type(c), observed.is_some());
        }
    }
}
