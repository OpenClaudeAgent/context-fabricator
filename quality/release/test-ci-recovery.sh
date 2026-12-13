#!/bin/bash
# Offline fixtures. Never call GitHub or touch the checkout's refs.
set -euo pipefail
source "$(dirname "$0")/../toolchain/environment.sh"
source "$quality_root/quality/macos/ui-coverage.sh"
work=$(quality_workspace ci-recovery)
trap 'rm -rf -- "$work"' EXIT
cd "$work"

pair() {
    mkdir -p "$1/coverage/native.xccovarchive"
    touch "$1/coverage/native.xccovreport"
}
pair native-ui-answers-1/app.test
pair native-ui-foundation/app.test
mkdir -p native-ui-github-1
touch native-ui-github-1/xcode.log
pair native-ui-github-2/app.old
pair native-ui-github-10/app.latest
inputs=()
for shard in answers github foundation; do native_coverage_pair . "$shard"; done
[[ ${#inputs[@]} == 6 && ${inputs[2]} == ./native-ui-github-10/app.latest/coverage/native.xccovreport ]]
pair native-ui-github-10/app.duplicate
if native_coverage_pair . github 2>/dev/null; then exit 1; fi
mkdir -p native-ui-github-11/coverage
touch native-ui-github-11/coverage/native.xccovreport
if native_coverage_pair . github 2>/dev/null; then exit 1; fi
if native_coverage_pair . missing 2>/dev/null; then exit 1; fi
echo "Coverage selection passed (mixed attempts, missing archive, duplicate and missing group)."

mkdir repo
cd repo
git init -q
git config user.name Test
git config user.email test@example.invalid
git config commit.gpgsign false
git config core.hooksPath /dev/null
git commit --allow-empty -qm base
export ACCEPT_REUSE=true RUN=42 GITHUB_REPOSITORY=fixture/repo GITHUB_OUTPUT="$work/out"
base=$(git rev-parse HEAD)
cat > "$work/gh" <<'STUB'
#!/bin/bash
[[ $1 == api ]] || exit 1
case "$2" in
    repos/fixture/repo/actions/runs/42) cat ../origin ;;
    */jobs\?*) cat ../jobs ;;
    */artifacts\?*) cat ../artifacts ;;
    *) exit 1 ;;
esac
STUB
chmod +x "$work/gh"
export PATH="$work:$PATH"
cat > ../origin <<EOF
{"path":".github/workflows/release.yml","event":"workflow_dispatch","head_branch":"main",
 "head_repository":{"full_name":"fixture/repo"},"head_sha":"$base","conclusion":"failure"}
EOF
cat > ../artifacts <<'EOF'
{"artifacts":[{"name":"release-linux-amd64","expired":false,"size_in_bytes":100},
              {"name":"release-macos-arm64","expired":false,"size_in_bytes":100}]}
EOF
jq -Rn '[inputs | {name: ., conclusion: "success"}] | {jobs: .,total_count:length}' > ../jobs <<'EOF'
Verify candidate version and revision
Qualify macOS / Swift and Rust quality gates
Qualify macOS / macOS product and packaged backend
Qualify macOS / macOS runtime diagnostics and controlled failures
Qualify macOS / macOS arm64 release package
Qualify Qt / Debian package and pinned CPU runtime (Linux x86-64)
Qualify Qt / Qt sanitizers (macOS arm64)
Qualify Qt / Qt coverage (macOS arm64)
Qualify Qt / Qt sanitizers (Linux x86-64)
Qualify Qt / Qt coverage (Linux x86-64)
EOF
change() {
    mkdir -p "$(dirname "$1")"
    touch "$1"
    git add -- "$1"
    git commit -qm test
}
verify() {
    : > "$GITHUB_OUTPUT"
    bash "$quality_root/quality/release/verify-ui-retry.sh"
}
reject() {
    if verify >/dev/null 2>&1; then echo "Unexpected reuse approval" >&2; exit 1; fi
    [[ ! -s "$GITHUB_OUTPUT" ]]
}
change desktop/macos/UITests/Features/Case.swift
reject
jq '.jobs[0].steps = [{name:"Record versioned preview", conclusion:"success"}]' ../jobs > ../preview
mv ../preview ../jobs
verify
grep -qx 'packages=42' "$GITHUB_OUTPUT"
grep -qx 'recheck_qt=false' "$GITHUB_OUTPUT"
jq '.jobs[-1].conclusion="failure"' ../jobs > ../failed
mv ../failed ../jobs
verify
grep -qx 'recheck_qt=true' "$GITHUB_OUTPUT"
jq '.jobs[-1].conclusion="success"' ../jobs > ../passed
mv ../passed ../jobs
change desktop/qt/tests/WindowScenarios.cpp
verify
grep -qx 'recheck_qt=true' "$GITHUB_OUTPUT"
ACCEPT_REUSE=false reject
jq '.artifacts[0].expired=true' ../artifacts > ../expired
mv ../artifacts ../valid
mv ../expired ../artifacts
reject
mv ../valid ../artifacts
jq '.jobs[2].conclusion="failure"' ../jobs > ../bad
mv ../jobs ../ok
mv ../bad ../jobs
reject
mv ../ok ../jobs
change desktop/macos/App/Feature.swift
reject
git rm -q desktop/macos/App/Feature.swift
git commit -qm revert
change .github/workflows/quality.yml
reject
echo "Preview recovery passed (Swift edits, Qt failure, Qt edits, disabled reuse, unversioned run, expiry, failed product gate, product and workflow changes)."
