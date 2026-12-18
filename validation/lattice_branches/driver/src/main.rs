//! Execute the two fixture branches through the pinned Lattice runtime.
//!
//! The driver writes Choregraph projection snapshots, one raw session per
//! branch, and the adapter receive log. A separate normalizer writes the
//! manifest and runtime receipt.

use std::collections::HashMap;
use std::env;
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use choregraph_choreography as cc;
use lattice::engine::protocol as lp;
use lp::shell::{
    AdapterDispatch, AdapterProfile, Adapters, ProtocolAdapter, ProtocolAuthority, Runtime,
    SessionRepository, StoreError,
};

const MAX_ENVELOPE_BYTES: u64 = 4096;
const TIMEOUT_MS: u64 = 1000;

fn span() -> cc::SourceSpan {
    cc::SourceSpan { start: 0, end: 8 }
}

fn identity(seed: &str) -> lp::Identity {
    lp::Identity::new(format!("blake3:{}", blake3::hash(seed.as_bytes()).to_hex()))
        .unwrap_or_else(|error| panic!("identity failed: {error:?}"))
}

fn end() -> cc::ChoreographyNode {
    cc::ChoreographyNode::End { span: span() }
}

fn communication(
    from: u32,
    to: u32,
    label: u32,
    payload_tag: u32,
    next: cc::ChoreographyNode,
) -> cc::ChoreographyNode {
    cc::ChoreographyNode::Communication {
        from: cc::RoleId(from),
        to: cc::RoleId(to),
        label: cc::LabelId(label),
        payload_tag: cc::PayloadTag(payload_tag),
        next: Box::new(next),
        span: span(),
    }
}

fn transfer(
    from: u32,
    to: u32,
    label: u32,
    payload_tag: u32,
    value: u32,
    next: cc::ChoreographyNode,
) -> cc::ChoreographyNode {
    cc::ChoreographyNode::Transfer {
        from: cc::RoleId(from),
        to: cc::RoleId(to),
        label: cc::LabelId(label),
        payload_tag: cc::PayloadTag(payload_tag),
        value: cc::ValueId(value),
        next: Box::new(next),
        span: span(),
    }
}

fn branch(label: u32, sender: u32, receiver: u32, value: u32) -> cc::ChoiceBranch {
    let body = communication(
        1,
        2,
        label,
        3,
        communication(1, 3, label, 3, transfer(sender, receiver, 3, value, value, end())),
    );
    cc::ChoiceBranch {
        label: cc::LabelId(label),
        body,
        span: span(),
    }
}

fn source() -> cc::RoleChoreographySource {
    cc::RoleChoreographySource {
        schema: cc::ROLE_CHOREOGRAPHY_SCHEMA.to_owned(),
        limits: cc::ChoreographyLimits::reviewed(),
        imports: Vec::new(),
        roles: vec![
            cc::RoleDeclaration {
                id: cc::RoleId(1),
                kind: cc::RoleKind::Native,
                span: span(),
            },
            cc::RoleDeclaration {
                id: cc::RoleId(2),
                kind: cc::RoleKind::Native,
                span: span(),
            },
            cc::RoleDeclaration {
                id: cc::RoleId(3),
                kind: cc::RoleKind::Native,
                span: span(),
            },
        ],
        values: vec![
            cc::ValueDeclaration {
                id: cc::ValueId(1),
                payload_tag: cc::PayloadTag(1),
                initial_owner: cc::RoleId(2),
                span: span(),
            },
            cc::ValueDeclaration {
                id: cc::ValueId(2),
                payload_tag: cc::PayloadTag(2),
                initial_owner: cc::RoleId(3),
                span: span(),
            },
        ],
        protocol: cc::ChoreographyNode::Choice {
            decider: cc::RoleId(1),
            branches: vec![branch(1, 2, 3, 1), branch(2, 3, 2, 2)],
            span: span(),
        },
        non_claims: cc::REQUIRED_NON_CLAIMS.iter().map(|item| (*item).to_owned()).collect(),
    }
}

fn local_name(role: u32) -> String {
    match role {
        1 => "A".to_owned(),
        2 => "B".to_owned(),
        3 => "C".to_owned(),
        other => panic!("unexpected role {other}"),
    }
}

struct MemoryRepository(Mutex<HashMap<String, lp::SessionRecord>>);

impl SessionRepository for MemoryRepository {
    fn create(&self, session: &lp::SessionRecord) -> Result<(), StoreError> {
        let mut sessions = self.0.lock().map_err(|_| StoreError::Unavailable)?;
        if sessions.insert(session.plan.session.as_str().to_owned(), session.clone()).is_some() {
            return Err(StoreError::Conflict);
        }
        Ok(())
    }

    fn load(&self, identity: &lp::Identity) -> Result<Option<lp::SessionRecord>, StoreError> {
        let sessions = self.0.lock().map_err(|_| StoreError::Unavailable)?;
        Ok(sessions.get(identity.as_str()).cloned())
    }

    fn commit(
        &self,
        expected_version: u64,
        session: &lp::SessionRecord,
        _event: &lp::SessionEvent,
    ) -> Result<(), StoreError> {
        let mut sessions = self.0.lock().map_err(|_| StoreError::Unavailable)?;
        let key = session.plan.session.as_str().to_owned();
        match sessions.get(&key) {
            Some(current) if current.version == expected_version => {
                sessions.insert(key, session.clone());
                Ok(())
            }
            Some(_) => Err(StoreError::Conflict),
            None => Err(StoreError::Unavailable),
        }
    }
}

struct FixtureAuthority;

impl ProtocolAuthority for FixtureAuthority {
    fn authorize(
        &self,
        _session: &lp::SessionRecord,
        envelope: &lp::MessageEnvelope,
    ) -> Result<lp::Identity, lp::Issue> {
        Ok(identity(&format!("authority:{}", envelope.identity.as_str())))
    }
}

struct CheckingAdapter {
    role: lp::RoleId,
    profile: AdapterProfile,
    received: Arc<Mutex<Vec<serde_json::Value>>>,
}

impl ProtocolAdapter for CheckingAdapter {
    fn profile(&self) -> &AdapterProfile {
        &self.profile
    }

    fn dispatch(
        &self,
        envelope: &lp::MessageEnvelope,
        limits: &lp::AdapterLimits,
    ) -> AdapterDispatch {
        let valid = envelope.destination_role == self.role
            && envelope.source_role != self.role
            && envelope.schema == lp::ENVELOPE_SCHEMA
            && !envelope.attempt.as_str().is_empty()
            && !envelope.identity.as_str().is_empty()
            && envelope.label.0 != 0
            && envelope.payload_tag.0 <= 3
            && limits.max_envelope_bytes <= MAX_ENVELOPE_BYTES
            && limits.timeout_ms <= TIMEOUT_MS;
        if !valid {
            return AdapterDispatch::RejectedBeforeStart;
        }
        let record = serde_json::json!({
            "role": self.role.0,
            "message": envelope.identity.as_str(),
            "attempt": envelope.attempt.as_str(),
            "session": envelope.session.as_str(),
            "source": envelope.source_role.0,
            "target": envelope.destination_role.0,
            "label": envelope.label.0,
            "payload_tag": envelope.payload_tag.0,
            "value": envelope.value.map(|value| value.0),
            "payload_reference": envelope.payload_reference.as_str(),
        });
        match self.received.lock() {
            Ok(mut received) => {
                received.push(record);
                AdapterDispatch::Started
            }
            Err(_) => AdapterDispatch::ObservedFailure,
        }
    }
}

fn placements(cohort: &lp::Cohort) -> Vec<lp::RolePlacement> {
    cohort
        .roles
        .iter()
        .map(|definition| lp::RolePlacement {
            role: definition.role,
            adapter_cohort: identity(&format!("adapter-{}", definition.role.0)),
            limits: lp::reviewed_limits(lp::ReviewedLimits {
                max_envelope_bytes: MAX_ENVELOPE_BYTES,
                timeout_ms: TIMEOUT_MS,
            }),
            kind: lp::PlacementKind::Native {
                runtime_route: identity(&format!("route-{}", definition.role.0)),
            },
        })
        .collect()
}

fn adapters(cohort: &lp::Cohort) -> (Adapters, Vec<Arc<Mutex<Vec<serde_json::Value>>>>) {
    let mut native = HashMap::new();
    let mut logs = Vec::new();
    for definition in &cohort.roles {
        let route = identity(&format!("route-{}", definition.role.0));
        let received = Arc::new(Mutex::new(Vec::new()));
        logs.push(Arc::clone(&received));
        native.insert(
            route.as_str().to_owned(),
            Box::new(CheckingAdapter {
                role: definition.role,
                profile: AdapterProfile::Native {
                    cohort: identity(&format!("adapter-{}", definition.role.0)),
                    runtime_route: route,
                },
                received,
            }) as Box<dyn ProtocolAdapter>,
        );
    }
    (Adapters::new(native, HashMap::new()), logs)
}

fn describe(error: &lp::Error) -> String {
    format!("{error:?}")
}

fn step(
    runtime: &Runtime<'_>,
    session: &lp::SessionRecord,
    source: u32,
    label: u32,
    payload_reference: &str,
) -> Result<lp::SessionRecord, String> {
    let request = lp::ActionRequest {
        source: lp::RoleId(source),
        label: lp::LabelId(label),
        payload_reference: identity(payload_reference),
    };
    let result = runtime.dispatch(session, request).map_err(|error| describe(&error))?;
    let attempt = result
        .session
        .attempts
        .iter()
        .find(|attempt| attempt.identity == result.attempt)
        .cloned()
        .ok_or_else(|| "dispatch did not retain its attempt".to_owned())?;
    let mut next = result.session;
    for envelope in &attempt.messages {
        next = runtime
            .observe(
                &next,
                envelope,
                true,
                identity(&format!("evidence:{}", envelope.identity.as_str())),
                None,
            )
            .map_err(|error| describe(&error))?;
    }
    runtime
        .settle(&next, &result.attempt)
        .map_err(|error| describe(&error))
}

fn run_branch(
    cohort: &lp::Cohort,
    branch: &str,
    nonce: &str,
) -> Result<(lp::SessionRecord, Vec<serde_json::Value>), String> {
    let (label, sender) = match branch {
        "left" => (1_u32, 2_u32),
        "right" => (2_u32, 3_u32),
        other => return Err(format!("unknown branch {other}")),
    };
    let plan = lp::plan_session(cohort.clone(), placements(cohort), identity(nonce))
        .map_err(|error| describe(&error))?;
    let repository = MemoryRepository(Mutex::new(HashMap::new()));
    let authority = FixtureAuthority;
    let (adapters, logs) = adapters(cohort);
    let runtime = Runtime::new(&repository, &authority, &adapters);
    let mut session = runtime.create(plan).map_err(|error| describe(&error))?;
    let reference = format!("choice:{branch}");
    session = step(&runtime, &session, 1, label, &reference)?;
    session = step(&runtime, &session, 1, label, &reference)?;
    session = step(&runtime, &session, 1, label, &reference)?;
    let value = if branch == "left" { "x" } else { "y" };
    session = step(&runtime, &session, sender, 3, &format!("fixture:{value}"))?;
    if session.status != lp::SessionStatus::Complete {
        return Err(format!("branch {branch} ended with status {:?}", session.status));
    }
    let mut received = Vec::new();
    for log in logs {
        let entries = log.lock().map_err(|_| "adapter log poisoned".to_owned())?;
        received.extend(entries.iter().cloned());
    }
    Ok((session, received))
}

fn write(out: &PathBuf, name: &str, bytes: &[u8]) -> Result<(), String> {
    fs::write(out.join(name), bytes).map_err(|error| format!("write {name}: {error}"))
}

fn main() -> Result<(), String> {
    let mut out: Option<PathBuf> = None;
    let mut args = env::args().skip(1);
    while let Some(argument) = args.next() {
        match argument.as_str() {
            "--out" => out = Some(PathBuf::from(args.next().ok_or("--out needs a value")?)),
            other => return Err(format!("unexpected argument {other}")),
        }
    }
    let out = out.ok_or("--out is required")?;
    fs::create_dir_all(&out).map_err(|error| format!("create output: {error}"))?;

    let admitted = cc::admit_source(source()).map_err(|errors| format!("admission: {errors:?}"))?;
    let projected = cc::project_all(&admitted).map_err(|errors| format!("projection: {errors:?}"))?;
    let bundle = cc::build_projection_bundle(
        &admitted,
        &cc::ProjectionMaterials::reviewed(
            b"lattice-role-protocol-source",
            b"lattice-role-protocol-evaluated",
        ),
    )
    .map_err(|errors| format!("bundle: {errors:?}"))?;

    write(&out, "global.json", &serde_json::to_vec(&projected.global).map_err(|e| e.to_string())?)?;
    for local in &projected.locals.locals {
        let name = format!("local-{}.json", local_name(local.role.0));
        write(&out, &name, &serde_json::to_vec(local).map_err(|e| e.to_string())?)?;
    }
    write(&out, "global.packed", &bundle.global().packed_bytes)?;
    for local in bundle.locals() {
        let name = format!("local-{}.packed", local_name(local.role.0));
        write(&out, &name, &local.artifact.packed_bytes)?;
    }
    write(&out, "local-set.packed", &bundle.local_set().packed_bytes)?;
    write(&out, "projection.packed", &bundle.receipt().packed_bytes)?;

    let cohort = lp::admit_projection(lp::FrozenProjection {
        projected: &projected,
        bundle: &bundle,
    })
    .map_err(|error| {
        let message = format!("intake refused: {}", describe(&error));
        let _ = write(&out, "intake.json", br#"{"status":"refused"}"#);
        message
    })?;
    write(&out, "intake.json", br#"{"status":"accepted"}"#)?;

    for branch in ["left", "right"] {
        let (session, received) = run_branch(&cohort, branch, &format!("nonce:{branch}"))?;
        write(
            &out,
            &format!("session-{branch}.json"),
            &serde_json::to_vec(&session).map_err(|e| e.to_string())?,
        )?;
        write(
            &out,
            &format!("received-{branch}.json"),
            &serde_json::to_vec(&received).map_err(|e| e.to_string())?,
        )?;
    }
    println!("driver complete");
    Ok(())
}
