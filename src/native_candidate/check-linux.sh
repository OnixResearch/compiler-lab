#!/bin/sh
# Debian 13 ARM64 packages: bubblewrap gcc libc6-dev clang-19 llvm-19 lld-19 musl-dev jq.
# From the repository root: sh src/native_candidate/check-linux.sh target/debug/compiler-lab
# On an unsupported host, append --unavailable. This test does not change host policy.
set -eu
umask 077

lab=${1:?Specify the compiler-lab binary}
mode=${2:-}
fixture=src/native_candidate/fixtures
base=$(mktemp -d "${TMPDIR:-/tmp}/compiler-lab-native.XXXXXXXX")
base=$(cd "$base" && pwd -P)
printf 'Evidence directory: %s\n' "$base"

run() {
    name=$1 case_name=$2 assembly=$3 expected=$4 deadline=$5
    code=0
    "$lab" native-candidate --isolation linux --case "$fixture/$case_name.json" \
        --assembly "$assembly" --out "$base/$name" --timeout-ms "$deadline" \
        --max-storage-mib 64 --min-free-mib 0 || code=$?
    if [ "$expected" = pass ]; then test "$code" -eq 0; else test "$code" -eq 1; fi
    jq -e --arg expected "$expected" '.outcome == $expected and .passed == ($expected == "pass")' \
        "$base/$name/report.json" >/dev/null
}

if [ "$mode" = --unavailable ]; then
    run unavailable scalar "$fixture/scalar.s" isolation_unavailable 30000
    jq -e '.linux_isolation.status == "unavailable"' "$base/unavailable/report.json" >/dev/null
    test ! -e "$base/unavailable/isolation-assembly.json"
    test ! -e "$base/unavailable/isolation-execution.json"
    exit 0
fi
test -z "$mode"
test "$(uname -s) $(uname -m)" = 'Linux aarch64'
test "$(id -u)" -ne 0

run correct scalar "$fixture/scalar.s" pass 30000
run buffers buffers "$fixture/buffers.s" pass 30000
run wrong scalar "$fixture/wrong-result.s" mismatch 30000
jq -e '.agreement and (.comparisons | length == 5) and all(.comparisons[]; .equal)' \
    "$base/correct/report.json" >/dev/null
jq -e '(.agreement | not) and any(.comparisons[]; .equal == false and .actual != .expected)' \
    "$base/wrong/report.json" >/dev/null

for stage in linux-policy-probe assembly assembly-inspection runner-build execution; do
    jq -e '.status == "verified" and .cleanup == "verified_init_exit" and (.policy_sha256 | length == 64)' \
        "$base/correct/isolation-$stage.json" >/dev/null
done
jq -e --slurpfile report "$base/correct/report.json" \
    '.identity.object_sha256 == $report[0].object_sha256 and .identity.text_sha256 == $report[0].bytes_sha256' \
    "$base/correct/isolation-execution.json" >/dev/null
object_digest=$(sha256sum "$base/correct/candidate.o")
jq -e --arg digest "${object_digest%% *}" '.object_sha256 == $digest' \
    "$base/correct/retained.json" >/dev/null

# This file contains synthetic bytes only. It is outside all admitted inputs.
printf 'sentinel\n' > "$base/private-input"
cat > "$base/denied.s" <<EOF
.text
.p2align 2
.globl candidate
candidate:
    ret
.incbin "$base/private-input"
EOF
run denied scalar "$base/denied.s" malformed_assembly 30000
jq -e '.status == "verified"' "$base/denied/isolation-assembly.json" >/dev/null
jq -e --arg path "$base/private-input" '.detail | contains($path)' "$base/denied/report.json" >/dev/null
test ! -e "$base/denied/isolation-execution.json"
test "$(cat "$base/private-input")" = sentinel

run deadline scalar "$fixture/timeout.s" timeout 3000
jq -e '.execution.status == "timeout"' "$base/deadline/report.json" >/dev/null
jq -e '.status == "verified" and .cleanup == "verified_init_exit" and .limits.wall_ms == 3000' \
    "$base/deadline/isolation-execution.json" >/dev/null
