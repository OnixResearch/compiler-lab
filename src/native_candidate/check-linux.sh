#!/bin/sh
# Packages for Debian 13 on x86-64 and AArch64: bubblewrap gcc libc6-dev clang-19 llvm-19 lld-19 musl-dev jq.
# Run the host control from the repository root on any host.
#   sh src/native_candidate/check-linux.sh target/debug/compiler-lab --host-control
# Run the refusal rows and the full control on an eligible non-root Linux x86-64 or AArch64 host.
#   sh src/native_candidate/check-linux.sh target/debug/compiler-lab --refusals
#   sh src/native_candidate/check-linux.sh target/debug/compiler-lab
# Run the unavailable control on an ineligible host.
#   sh src/native_candidate/check-linux.sh target/debug/compiler-lab --unavailable
# The controls do not change host policy.
set -eu
umask 077

lab=${1:?Specify the compiler-lab binary}
mode=${2:-}
fixture=src/native_candidate/fixtures
if [ "$(uname -m)" = x86_64 ]; then
    native_fixture=$fixture/linux-x86_64
else
    native_fixture=$fixture
fi
refusal_matrix=$fixture/linux-refusals.json
prerequisites=src/dataset/linux-target-prerequisites.json
base=$(mktemp -d "${TMPDIR:-/tmp}/compiler-lab-native.XXXXXXXX")
base=$(cd "$base" && pwd -P)
private_input=$base/private-input
printf 'Evidence directory: %s\n' "$base"

eligible() {
    [ "$(uname -s)" = Linux ] || return 1
    case $(uname -m) in
        aarch64|x86_64) ;;
        *) return 1 ;;
    esac
    [ "$(id -u)" -ne 0 ] || return 1
    [ "$(id -u)" = "$(id -ru)" ] || return 1
    [ "$(id -g)" = "$(id -rg)" ] || return 1
}

run() {
    name=$1
    case_name=$2
    assembly=$3
    expected=$4
    deadline=$5
    code=0
    "$lab" native-candidate --isolation linux --case "$fixture/$case_name.json" \
        --assembly "$assembly" --out "$base/$name" --timeout-ms "$deadline" \
        --max-storage-mib 64 --min-free-mib 0 || code=$?
    if [ "$expected" = pass ]; then test "$code" -eq 0; else test "$code" -eq 1; fi
    jq -e --arg expected "$expected" '.outcome == $expected and .passed == ($expected == "pass")' \
        "$base/$name/report.json" >/dev/null
}

# A refusal before any tool launch leaves no stage policy, no object, and no tool identity.
assert_unavailable_before_launch() {
    out=$1
    outcome=$2
    marker=$3
    jq -e --arg outcome "$outcome" --arg marker "$marker" '
        .outcome == $outcome and .passed == false and
        .linux_isolation.status == "unavailable" and
        .timings_ms.assembly == 0 and .timings_ms.execution == 0 and
        .timings_ms.isolation_setup == 0 and
        (has("tools") | not) and
        ((.detail // "") | contains($marker))
    ' "$out/report.json" >/dev/null
    test ! -e "$out/linux-stages"
    test -z "$(find "$out" -maxdepth 1 -name 'isolation-*.json' -print)"
    test ! -e "$out/candidate.o"
    test ! -e "$out/final.bin"
}

# A prerequisite refusal after the policy probe leaves no candidate stage record.
assert_unavailable_before_candidate() {
    out=$1
    outcome=$2
    marker=$3
    alternate=${4:-}
    jq -e --arg outcome "$outcome" --arg marker "$marker" --arg alternate "$alternate" '
        .outcome == $outcome and .passed == false and
        .linux_isolation.status == "unavailable" and
        .timings_ms.assembly == 0 and .timings_ms.execution == 0 and
        (((.detail // "") | contains($marker)) or
         (($alternate | length) > 0 and ((.detail // "") | contains($alternate))))
    ' "$out/report.json" >/dev/null
    test ! -e "$out/isolation-assembly.json"
    test ! -e "$out/isolation-execution.json"
    test ! -e "$out/candidate.o"
    test ! -e "$out/final.bin"
}

# The host control shows isolation_unavailable before the gate can start a tool.
host_control() {
    check_refusal_matrix
    out=$base/host-control
    code=0
    "$lab" native-candidate --isolation linux --case "$fixture/scalar.json" \
        --assembly "$native_fixture/scalar.s" --out "$out" --timeout-ms 30000 \
        --max-storage-mib 64 --min-free-mib 0 || code=$?
    test "$code" -eq 1
    assert_unavailable_before_launch "$out" isolation_unavailable "non-root Linux"
    printf 'The host is ineligible. The control refused before any tool launch.\n'
}

# The matrix keeps every refusal apart. No row claims native evidence.
check_refusal_matrix() {
    jq -e '
        . as $doc |
        ($doc.rows | length) as $count |
        ([$doc.rows[] | [.outcome, .class, .detail]] | unique | length) == $count and
        all($doc.rows[]; .native_evidence == false) and
        ([$doc.rows[].id] | unique | length) == $count
    ' "$refusal_matrix" >/dev/null
    jq -e '.excluded_evidence | index("Apple-container guest receipts") != null' \
        "$prerequisites" >/dev/null
    jq -e '.excluded_evidence | index("teacher runs") != null' \
        "$prerequisites" >/dev/null
}

record() {
    jq -nc --arg id "$1" --arg status "$2" --arg outcome "$3" --arg detail "$4" \
        '{id: $id, status: $status, outcome: $outcome, detail: $detail}' >> "$base/refusals.jsonl"
}

# Run one absent prerequisite row. The row stays unobserved when the host supplies the prerequisite.
observe_missing() {
    id=$1
    path=$2
    if [ -e "$path" ]; then
        record "$id" not_observed isolation_unavailable "The host supplies $path"
        return 0
    fi
    out=$base/$id
    code=0
    "$lab" native-candidate --isolation linux --case "$fixture/scalar.json" \
        --assembly "$native_fixture/scalar.s" --out "$out" --timeout-ms 30000 \
        --max-storage-mib 64 --min-free-mib 0 || code=$?
    test "$code" -eq 1
    assert_unavailable_before_launch "$out" isolation_unavailable "$path"
    record "$id" observed isolation_unavailable "$path"
}

refusal_rows() {
    check_refusal_matrix
    : > "$base/refusals.jsonl"
    boundary_ready=1

    # A guest receipt stays excluded evidence. It needs an Apple-hosted guest.
    record guest-receipt not_observed excluded_evidence \
        "The target matrix excludes Apple-container guest receipts"

    observe_missing missing-bubblewrap /usr/bin/bwrap
    if [ ! -e /usr/bin/bwrap ]; then boundary_ready=0; fi

    if [ "$(uname -m)" = x86_64 ]; then
        compiler=/usr/bin/x86_64-linux-gnu-gcc
    else
        compiler=/usr/bin/aarch64-linux-gnu-gcc
    fi
    missing_tool=
    for tool in "$compiler" /usr/bin/clang-19 \
        /usr/bin/llvm-objdump-19 /usr/bin/ld.lld-19
    do
        if [ ! -e "$tool" ]; then missing_tool=$tool; break; fi
    done
    if [ -n "$missing_tool" ]; then
        out=$base/missing-target-tool
        code=0
        "$lab" native-candidate --isolation linux --case "$fixture/scalar.json" \
            --assembly "$native_fixture/scalar.s" --out "$out" --timeout-ms 30000 \
            --max-storage-mib 64 --min-free-mib 0 || code=$?
        test "$code" -eq 1
        assert_unavailable_before_candidate "$out" isolation_unavailable "$missing_tool"
        record missing-target-tool observed isolation_unavailable "$missing_tool"
        boundary_ready=0
    else
        record missing-target-tool not_observed isolation_unavailable \
            "The host supplies all selected target tools"
    fi

    # The namespace probe needs Bubblewrap and the user namespace entry.
    if [ "$boundary_ready" -eq 1 ] && [ -r /proc/self/ns/user ]; then
        out=$base/namespace-probe
        code=0
        "$lab" native-candidate --isolation linux --case "$fixture/scalar.json" \
            --assembly "$native_fixture/scalar.s" --out "$out" --timeout-ms 30000 \
            --max-storage-mib 64 --min-free-mib 0 || code=$?
        detail=$(jq -r '.detail // ""' "$out/report.json")
        case $detail in
            *namespace*|*Namespace*|*"Operation not permitted"*)
                record missing-namespace observed isolation_unavailable "$detail"
                assert_unavailable_before_candidate "$out" isolation_unavailable "namespace" \
                    "Operation not permitted"
                boundary_ready=0
                ;;
            *)
                status=$(jq -r '.linux_isolation.status // "unavailable"' "$out/report.json")
                if [ "$status" = available ]; then
                    record missing-namespace not_observed isolation_unavailable \
                        "The host starts the Linux policy probe"
                else
                    record missing-namespace not_observed isolation_unavailable \
                        "The policy probe failed without a namespace cause: $detail"
                    boundary_ready=0
                fi
                ;;
        esac
    else
        if [ -e /usr/bin/bwrap ]; then
            record missing-namespace not_observed isolation_unavailable \
                "The host has no unprivileged user namespace entry"
        else
            record missing-namespace not_observed isolation_unavailable \
                "Bubblewrap is absent, so the namespace probe cannot start"
        fi
        boundary_ready=0
    fi

    if [ "$boundary_ready" -eq 1 ]; then
        # A candidate read outside its admitted inputs fails inside the verified boundary.
        printf 'sentinel\n' > "$private_input"
        cat > "$base/denied.s" <<EOF
.text
.p2align 2
.globl candidate
candidate:
    ret
.incbin "$private_input"
EOF
        run denied scalar "$base/denied.s" malformed_assembly 30000
        jq -e --arg path "$private_input" '.detail | contains($path)' \
            "$base/denied/report.json" >/dev/null
        jq -e '.status == "verified" and (.policy_sha256 | length == 64)' \
            "$base/denied/isolation-assembly.json" >/dev/null
        test ! -e "$base/denied/isolation-execution.json"
        test "$(cat "$private_input")" = sentinel
        denied_detail=$(jq -r '.detail // ""' "$base/denied/report.json")
        record denied-private-read observed malformed_assembly "$denied_detail"

        # A malformed candidate fails the same stage without a private path in the detail.
        run malformed scalar "$fixture/malformed.s" malformed_assembly 30000
        jq -e --arg path "$private_input" '(.detail | contains($path)) | not' \
            "$base/malformed/report.json" >/dev/null
        jq -e '.status == "verified"' "$base/malformed/isolation-assembly.json" >/dev/null
        test ! -e "$base/malformed/isolation-execution.json"
        test "$(jq -r .detail "$base/denied/report.json")" != \
            "$(jq -r .detail "$base/malformed/report.json")"
        malformed_detail=$(jq -r '.detail // ""' "$base/malformed/report.json")
        record malformed-candidate-bytes observed malformed_assembly "$malformed_detail"
    else
        record denied-private-read not_observed malformed_assembly \
            "The boundary prerequisite is absent"
        record malformed-candidate-bytes not_observed malformed_assembly \
            "The boundary prerequisite is absent"
    fi

    jq -s '{schema: 1, rows: .}' "$base/refusals.jsonl" > "$base/refusals.json"
    jq -e '
        . as $doc |
        all($doc.rows[]; .status == "observed" or .status == "not_observed") and
        ([$doc.rows[].id] | unique | length) == ($doc.rows | length) and
        any($doc.rows[]; .status == "observed")
    ' "$base/refusals.json" >/dev/null
    printf 'Refusal rows: %s\n' "$base/refusals.json"
}

case $mode in
    --host-control)
        if eligible; then
            printf 'The host is eligible. Run --refusals and the full control.\n'
        else
            host_control
        fi
        exit 0
        ;;
    --unavailable)
        if eligible; then
            printf 'This host is eligible. The unavailable control needs an ineligible host.\n' >&2
            exit 1
        fi
        host_control
        exit 0
        ;;
    --refusals)
        if ! eligible; then
            printf 'The refusal rows need an eligible non-root Linux x86-64 or AArch64 host.\n' >&2
            exit 1
        fi
        refusal_rows
        exit 0
        ;;
    '')
        ;;
    *)
        printf 'Unknown control: %s\n' "$mode" >&2
        exit 2
        ;;
esac

if ! eligible; then
    printf 'The full control needs an eligible non-root Linux x86-64 or AArch64 host. Use --host-control.\n' >&2
    exit 1
fi

run correct scalar "$native_fixture/scalar.s" pass 30000
run buffers buffers "$native_fixture/buffers.s" pass 30000
run wrong scalar "$native_fixture/wrong-result.s" mismatch 30000
run abi scalar "$native_fixture/abi.s" abi_failure 30000
run buffers-abi buffers "$native_fixture/buffers-abi.s" abi_failure 30000
run input-write buffers "$native_fixture/buffers-input-write.s" crash 30000
run output-oob buffers "$native_fixture/buffers-output-oob.s" crash 30000
run wrong-output buffers "$native_fixture/buffers-wrong-output.s" mismatch 30000
jq -e '.agreement and (.comparisons | length == 5) and all(.comparisons[]; .equal)' \
    "$base/correct/report.json" >/dev/null
jq -e '(.agreement | not) and any(.comparisons[]; .equal == false and .actual != .expected)' \
    "$base/wrong/report.json" >/dev/null

for stage in linux-policy-probe assembly assembly-inspection runner-build execution
do
    jq -e '.status == "verified" and .cleanup == "verified_init_exit" and (.policy_sha256 | length == 64)' \
        "$base/correct/isolation-$stage.json" >/dev/null
done
jq -e --slurpfile report "$base/correct/report.json" \
    '.identity.object_sha256 == $report[0].object_sha256 and .identity.text_sha256 == $report[0].bytes_sha256' \
    "$base/correct/isolation-execution.json" >/dev/null
object_digest=$(sha256sum "$base/correct/candidate.o")
jq -e --arg digest "${object_digest%% *}" '.object_sha256 == $digest' \
    "$base/correct/retained.json" >/dev/null

# Preserved ABI state, buffer faults, and wrong output words stay distinct.
jq -e '.outcome == "abi_failure" and .passed == false' "$base/abi/report.json" >/dev/null
jq -e '.outcome == "abi_failure" and .passed == false' "$base/buffers-abi/report.json" >/dev/null
jq -e '.outcome == "crash" and .passed == false' "$base/input-write/report.json" >/dev/null
jq -e '.outcome == "crash" and .passed == false' "$base/output-oob/report.json" >/dev/null
jq -e '.outcome == "mismatch" and .passed == false' "$base/wrong-output/report.json" >/dev/null

# A replay reuses the retained case, assembly, object, and final bytes.
replay_out=$base/replay
replay_code=0
"$lab" native-candidate --replay "$base/correct" --out "$replay_out" --isolation linux \
    --timeout-ms 30000 --max-storage-mib 64 --min-free-mib 0 || replay_code=$?
test "$replay_code" -eq 0
jq -e '.outcome == "pass" and .agreement' "$replay_out/report.json" >/dev/null
jq -e --slurpfile original "$base/correct/retained.json" \
    '.previous_identity.object_sha256 == $original[0].object_sha256 and
     .previous_identity.bytes_sha256 == $original[0].bytes_sha256' \
    "$replay_out/report.json" >/dev/null
cmp "$base/correct/candidate.o" "$replay_out/candidate.o" >/dev/null
cmp "$base/correct/final.bin" "$replay_out/final.bin" >/dev/null

# This file contains synthetic bytes only. It is outside all admitted inputs.
printf 'sentinel\n' > "$private_input"
cat > "$base/denied.s" <<EOF
.text
.p2align 2
.globl candidate
candidate:
    ret
.incbin "$private_input"
EOF
run denied scalar "$base/denied.s" malformed_assembly 30000
jq -e '.status == "verified"' "$base/denied/isolation-assembly.json" >/dev/null
jq -e --arg path "$private_input" '.detail | contains($path)' \
    "$base/denied/report.json" >/dev/null
test ! -e "$base/denied/isolation-execution.json"
test "$(cat "$private_input")" = sentinel

# The malformed control fails the same stage without a private read.
run malformed scalar "$fixture/malformed.s" malformed_assembly 30000
jq -e --arg path "$private_input" '(.detail | contains($path)) | not' \
    "$base/malformed/report.json" >/dev/null
jq -e '.status == "verified"' "$base/malformed/isolation-assembly.json" >/dev/null
test ! -e "$base/malformed/isolation-execution.json"
test "$(jq -r .detail "$base/denied/report.json")" != \
    "$(jq -r .detail "$base/malformed/report.json")"

# A guest or teacher receipt stays outside the native candidate boundary.
jq -e '.excluded_evidence | index("Apple-container guest receipts") != null' \
    "$prerequisites" >/dev/null
jq -e '.excluded_evidence | index("teacher runs") != null' \
    "$prerequisites" >/dev/null

run deadline scalar "$native_fixture/timeout.s" timeout 3000
jq -e '.execution.status == "timeout"' "$base/deadline/report.json" >/dev/null
jq -e '.status == "verified" and .cleanup == "verified_init_exit" and .limits.wall_ms == 3000' \
    "$base/deadline/isolation-execution.json" >/dev/null
