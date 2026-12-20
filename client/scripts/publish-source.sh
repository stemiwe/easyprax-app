#!/bin/bash
# Export the open-source part of easyPrax (AGPL-3.0-or-later) to the public repo stemiwe/easyprax-app, one commit per run.
# Only tracked files under PATHS, minus EXCLUDE (deploy/signing scripts); docs, CLAUDE.md, the Django app and the history stay private.
# The ICD-10 catalogue is replaced by an empty list (third-party rights). README/LICENSE/THIRD_PARTY come from oss/.
# Usage: publish-source.sh [--push] ["commit message"]   (without --push: build the tree + commit locally, print the diff stat)
set -euo pipefail
proj=$(cd "$(dirname "$0")/../.." && pwd)
work=${OSS_WORK:-$(cd "$proj/../.." && pwd)/tmp/products/easyprax/oss}
repo=$work/easyprax-app.git
remote=git@github.com:stemiwe/easyprax-app.git
push=0; [ "${1:-}" = --push ] && { push=1; shift; }
msg=${1:-"easyPrax $(sed -n 's/^version = "\(.*\)"/\1/p' "$proj/Cargo.toml" | head -1)"}
PATHS=(client sync meet .cargo Cargo.toml Cargo.lock brand/logo.svg .github/workflows/build.yml)
EXCLUDE='^(client/scripts/release\.sh|sync/deploy\.sh|meet/deploy\.sh|meet/create-server\.sh)$'
mkdir -p "$work"
[ -d "$repo" ] || { git clone --bare "$remote" "$repo" 2>/dev/null || git init -q --bare -b main "$repo"; }
stage=$work/stage-$(date +%Y%m%d-%H%M%S)
mkdir "$stage"
git -C "$proj" ls-files -z -- "${PATHS[@]}" | tr '\0' '\n' | grep -Ev "$EXCLUDE" | while IFS= read -r f; do
    [ -e "$proj/$f" ] && printf '%s\0' "$f"; done | tar -C "$proj" --null -T - -cf - | tar -C "$stage" -xf -
printf '[]\n' > "$stage/client/src/assets/icd10.json"
cp "$proj/oss/README.md" "$proj/oss/LICENSE" "$proj/oss/THIRD_PARTY.md" "$stage/"
cp "$proj/oss/gitignore" "$stage/.gitignore"
# private references must not slip out
if grep -rIlE --exclude=publish-source.sh 'Andrea|Menghini|summerloud|@gmx\.|psychotherapie-menghini|91\.99\.117' "$stage"; then
    echo "STOP: private references above; nothing committed ($stage)." >&2; exit 1; fi
export GIT_DIR=$repo GIT_WORK_TREE=$stage
export GIT_AUTHOR_NAME=stemiwe GIT_AUTHOR_EMAIL=13886080+stemiwe@users.noreply.github.com
export GIT_COMMITTER_NAME=$GIT_AUTHOR_NAME GIT_COMMITTER_EMAIL=$GIT_AUTHOR_EMAIL
git add -A
if git diff --cached --quiet 2>/dev/null && git rev-parse -q --verify HEAD >/dev/null; then echo "no changes"
else git commit -q -m "$msg"; git show --stat --format='%h %s' HEAD | tail -3; fi
[ $push = 1 ] && git push -q "$remote" HEAD:main && echo "pushed to $remote"
echo "stage: $stage"
