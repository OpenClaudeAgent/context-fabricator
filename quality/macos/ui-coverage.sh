#!/bin/bash
# Each group may have passed on a different GitHub run attempt. A failed
# group's diagnostic bundle is never a source of coverage.
native_coverage_pair() {
    local root=$1 shard=$2 directory attempt newest=0 report archive
    local selected="$1/native-ui-$2" count=0
    for directory in "$root/native-ui-$shard-"*; do
        [[ -d $directory ]] || continue
        attempt=${directory##*-}
        [[ $attempt =~ ^[1-9][0-9]*$ && $directory == "$root/native-ui-$shard-$attempt" ]] || continue
        if (( attempt > newest )); then
            newest=$attempt
            selected=$directory
        fi
    done
    # Also accept a single unversioned directory for locally collected reports.
    for report in "$selected"/app.*/coverage/*.xccovreport "$selected"/coverage/*.xccovreport; do
        [[ -f $report ]] || continue
        archive=${report%.xccovreport}.xccovarchive
        if [[ ! -d $archive ]]; then
            echo "Missing archive for $report" >&2
            return 1
        fi
        count=$((count + 1))
        inputs+=("$report" "$archive")
    done
    if [[ $count != 1 ]]; then
        echo "Expected one coverage pair in $selected, found $count." >&2
        return 1
    fi
}
