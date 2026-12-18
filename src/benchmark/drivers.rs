//! External driver evidence for benchmark comparisons.

use super::{Language, Report, Target};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::Path};

impl Target {
    // r[impl benchmarks.tool_identity]
    fn visit_drivers(&self, mut visit: impl FnMut(&str)) {
        let roles: &[&str] = match self {
            Self::C { compiler, .. } | Self::Cpp { compiler, .. } => {
                let cpp = matches!(self, Self::Cpp { .. });
                if compiler.name != "selected" {
                    let language = if cpp { "cpp" } else { "c" };
                    visit(&format!("{language}-{}", compiler.name));
                    return;
                }
                if cpp {
                    &["cpp-compiler"]
                } else {
                    &["c-compiler"]
                }
            }
            Self::Source { language, .. } => match language {
                Language::Swift => &["swift-compiler"],
                Language::Kotlin => &["kotlin-compiler", "java"],
                Language::Go => &["go-compiler"],
                Language::Java => &["javac", "java"],
                Language::Zig => &["zig-compiler"],
                Language::Ocaml => &["ocaml-compiler"],
                Language::Haskell => &["haskell-compiler"],
                Language::Javascript => &["node"],
            },
            Self::Rust { backend, .. } => {
                if let Some((plugin, _)) = backend.daemon_tools() {
                    visit(plugin);
                }
                &["rustc", "cargo", "cargo-launcher"]
            }
            Self::Clif { .. } | Self::Wasm { .. } => &[],
        };
        for role in roles {
            visit(role);
        }
    }
}

#[derive(PartialEq, Eq, Serialize, Deserialize)]
struct Driver {
    path: Option<String>,
    blake3: Option<String>,
}

impl Driver {
    fn from_report(report: &Report, role: &str) -> Self {
        let (probe, path, hash) = match role {
            "rustc" | "cargo" => {
                let toolchain = report
                    .identities
                    .get("rust")
                    .and_then(|v| v.get("toolchain"));
                let hash = if role == "cargo" {
                    "cargo_blake3"
                } else {
                    "rustc_blake3"
                };
                (toolchain, role, hash)
            }
            _ => (report.identities.get(role), "path", "blake3"),
        };
        let field = |key: &str| probe.and_then(|v| v.get(key)?.as_str());
        // Read the recorded path. Its current contents are not baseline evidence.
        Self {
            path: field(path)
                .filter(|p| Path::new(p).is_absolute())
                .map(str::to_owned),
            blake3: field(hash)
                .and_then(|s| blake3::Hash::from_hex(s).ok())
                .map(|h| h.to_hex().to_string()),
        }
    }

    fn missing(&self) -> Option<&'static str> {
        if self.path.is_none() {
            Some("resolved path")
        } else if self.blake3.is_none() {
            Some("BLAKE3 digest")
        } else {
            None
        }
    }
}

#[derive(Serialize, Deserialize)]
pub(super) struct DriverPair {
    baseline: Driver,
    current: Driver,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum DriverMatch {
    Same,
    Different,
    Missing,
}

impl DriverPair {
    fn status(&self) -> DriverMatch {
        if self.baseline.missing().is_some() || self.current.missing().is_some() {
            DriverMatch::Missing
        } else if self.baseline != self.current {
            DriverMatch::Different
        } else {
            DriverMatch::Same
        }
    }

    pub(super) fn reason(&self, role: &str, allow_cross_compiler: bool) -> Option<String> {
        for (side, driver) in [("baseline", &self.baseline), ("current", &self.current)] {
            if let Some(field) = driver.missing() {
                return Some(format!("The {side} report has no valid {field} for {role}"));
            }
        }
        (!allow_cross_compiler && self.baseline != self.current).then(|| {
            format!("The resolved driver for {role} differs. See comparison.drivers for both paths and digests")
        })
    }
}

// r[impl benchmarks.cross_compiler]
pub(super) fn compare(
    target: &Target,
    baseline: &Report,
    current: &Report,
    drivers: &mut BTreeMap<String, DriverPair>,
) -> DriverMatch {
    let mut status = DriverMatch::Same;
    target.visit_drivers(|role| {
        let pair = match drivers.get(role) {
            Some(pair) => pair,
            None => drivers
                .entry(role.to_owned())
                .or_insert_with(|| DriverPair {
                    baseline: Driver::from_report(baseline, role),
                    current: Driver::from_report(current, role),
                }),
        };
        // A known difference cannot excuse another driver's absent evidence.
        status = status.max(pair.status());
    });
    status
}

#[cfg(test)]
mod tests;
