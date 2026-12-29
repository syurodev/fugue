#!/usr/bin/env bash
# The version of a package, printed as `version=<v>` (for $GITHUB_OUTPUT).
# A version tag must be v<major>.<minor>.<patch>, optionally -alpha.<n>,
# -beta.<n> or -rc.<n>: anything else fails, before the name is used anywhere.
# A branch builds 0.0.0-dev.<short commit>.
# Input: REF_TYPE (tag or branch), REF_NAME, SHA; from git when unset.
set -euo pipefail

ref_type=${REF_TYPE:-branch}
sha=${SHA:-$(git -C "$(dirname "$0")" rev-parse HEAD)}

if [ "$ref_type" = tag ]; then
    number='(0|[1-9][0-9]*)'
    pattern="^v$number\\.$number\\.$number(-(alpha|beta|rc)\\.$number)?\$"
    if ! [[ ${REF_NAME:-} =~ $pattern ]]; then
        echo "::error::the tag is not v<major>.<minor>.<patch>[-alpha.<n>|-beta.<n>|-rc.<n>]" >&2
        exit 1
    fi
    echo "version=${REF_NAME#v}"
else
    if ! [[ $sha =~ ^[0-9a-f]{40}$ ]]; then
        echo "::error::the commit is not a full SHA" >&2
        exit 1
    fi
    echo "version=0.0.0-dev.${sha:0:7}"
fi
