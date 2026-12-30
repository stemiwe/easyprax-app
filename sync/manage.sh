#!/bin/bash
# Run the central practice & video-feature manager on `meet` from schachmaschine.
# Usage:
#   sync/manage.sh                                        Interactive terminal manager on meet
#   sync/manage.sh web [--port 8788]                      Start live web dashboard on 127.0.0.1:8788
#   sync/manage.sh refresh                                Pull snapshot into dashboard.html (sync/dashboard-data.js)
#   sync/manage.sh list                                   List practices
#   sync/manage.sh video on|off <id|#>                    Toggle video (disabling keeps existing links valid)
#   sync/manage.sh label <id|#> <name>                    Set operator label
#   sync/manage.sh new-code [--video] [--count N]         Create one-time access code(s)
#   sync/manage.sh codes                                  List access codes
#   sync/manage.sh suspend|resume <id|#>                  Suspend or resume a practice
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
case "${1:-}" in
    web|dashboard)
        shift
        exec python3 "$here/dashboard.py" --serve "$@"
        ;;
    refresh)
        shift
        exec python3 "$here/dashboard.py" --refresh "$@"
        ;;
    "")
        exec ssh -t meet /opt/easyprax-sync/server/manage
        ;;
    *)
        exec ssh meet /opt/easyprax-sync/server/manage "$@"
        ;;
esac
