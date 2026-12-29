#!/bin/bash
# Run the central practice & video-feature manager on `meet` from schachmaschine.
# Usage: sync/manage.sh [list | video on|off <id|#> | label <id|#> <name> | new-code [--video] [--count N] | codes | suspend <id|#> | resume <id|#>]
# Without arguments, opens the interactive manager.
set -euo pipefail
if [ $# -eq 0 ]; then
    exec ssh -t meet /opt/easyprax-sync/server/manage
else
    exec ssh meet /opt/easyprax-sync/server/manage "$@"
fi
