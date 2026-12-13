#!/bin/bash
set -euo pipefail
source "$(dirname "$0")/../toolchain/environment.sh"

require_mac
mkdir -p "$quality_dir/reports"
quality_begin_report reports lifecycle
echo "Lifecycle tool versions and telemetry reports in $reports"
{
    sw_vers
    xcodebuild -version
    xcrun swift --version
    rustc --version
    k6 version
    toxiproxy-server -version
    oasdiff --version
    java -jar "$tools_dir/openapi/generator.jar" version
    uvx --from schemathesis==4.33.4 schemathesis --version
} 2>&1 | tee "$reports/versions.log"

(
    cd "$quality_root/backend"
    cargo test --locked -p ctxfab-server --test telemetry -- --nocapture
) 2>&1 | tee "$reports/telemetry.log"

cd "$quality_root"
case ${1:-} in
    "") /bin/bash quality/macos/test-lifecycle-ui.sh ;;
    --telemetry-and-sanitizers) [[ -n ${CI:-} ]] || exit 2 ;;
    *) exit 2 ;;
esac
/bin/bash quality/macos/test-runtime-failures.sh
echo "Lifecycle qualification passed. Reports in $reports"
