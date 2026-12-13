#!/bin/bash
# Only test source may differ from the original qualifying run. In particular,
# workflow, packaging, fixture and smoke-test changes require a new qualification.
set -euo pipefail
[[ $ACCEPT_REUSE == true && $RUN =~ ^[1-9][0-9]*$ ]] || exit 1
api="repos/$GITHUB_REPOSITORY/actions/runs/$RUN"
base=$(gh api "$api" | jq -er --arg repo "$GITHUB_REPOSITORY" '
    select(.path == ".github/workflows/release.yml" and .event == "workflow_dispatch"
      and .head_repository.full_name == $repo and .head_branch == "main"
      and .conclusion == "failure") | .head_sha | select(test("^[a-f0-9]{40}$"))')
git merge-base --is-ancestor "$base" HEAD
git diff --name-only --exit-code "$base" HEAD -- . \
    ':(exclude,glob)desktop/macos/UITests/Features/**/*.swift' \
    ':(exclude,glob)desktop/qt/tests/*.cpp' ':(exclude,glob)desktop/qt/tests/*.h'
jobs=$(gh api "$api/jobs?per_page=100")
jq -e '
    .total_count == (.jobs | length) and
    any(.jobs[] | select(.name == "Verify candidate version and revision") | .steps[]?;
        .name == "Record versioned preview" and .conclusion == "success") and
    ([.jobs[] | select(.conclusion == "success") | .name] as $passed |
      ([
        "Verify candidate version and revision",
        "Qualify macOS / Swift and Rust quality gates",
        "Qualify macOS / macOS product and packaged backend",
        "Qualify macOS / macOS runtime diagnostics and controlled failures",
        "Qualify macOS / macOS arm64 release package",
        "Qualify Qt / Debian package and pinned CPU runtime (Linux x86-64)"
      ] - $passed) == [] and
      all(.jobs[];
        .conclusion == "success" or
        (.name | startswith("Qualify macOS / macOS UI tests (")) or
        .name == "Qualify macOS / Native Swift application coverage" or
        (.name | startswith("Qualify Qt / Qt ")) or
        (.conclusion == "skipped" and
          (.name == "Verify and assemble the packages" or .name == "Deliver packages to GitHub Releases"))))
' <<< "$jobs" >/dev/null
gh api "$api/artifacts?per_page=100" | jq -e '
    [.artifacts[] | select(.expired == false and .size_in_bytes > 0) | .name] as $available |
    (["release-macos-arm64", "release-linux-amd64"] - $available) == []
' >/dev/null

# Repeat the full Qt test matrix on any Qt test edit or incomplete test result.
recheck_qt=true
if git diff --quiet "$base" HEAD -- desktop/qt/tests && jq -e '
    [.jobs[] | select(.conclusion == "success") | .name] as $passed |
    ([
      "Qualify Qt / Qt sanitizers (macOS arm64)",
      "Qualify Qt / Qt coverage (macOS arm64)",
      "Qualify Qt / Qt sanitizers (Linux x86-64)",
      "Qualify Qt / Qt coverage (Linux x86-64)"
    ] - $passed) == [] and all(.jobs[] | select(.name | startswith("Qualify Qt / ")); .conclusion == "success")
' <<< "$jobs" >/dev/null; then
    recheck_qt=false
fi
printf 'packages=%s\nrecheck_qt=%s\n' "$RUN" "$recheck_qt" >> "$GITHUB_OUTPUT"
