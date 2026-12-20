#!/usr/bin/env bash
# After a failed fuzz job: copies every NEW file under **/testdata/fuzz/** (the
# minimized failing inputs `go test -fuzz` writes; files git does not track)
# into STAGE keeping their paths, so the job can upload only those as an
# artifact, and prints to the job summary the command that reruns each one.
#
#   $1  the artifact name (the job, and its matrix entry if any)
#   $2  STAGE, the directory to fill (default: $RUNNER_TEMP/fuzz-new)
#
# Writes found=true|false to $GITHUB_OUTPUT. Nothing else is copied, and the
# contents of the inputs are never printed. Never fails on an empty list.
set -euo pipefail

name=${1:?usage: fuzz-artifacts.sh ARTIFACT_NAME [STAGE]}
stage=${2:-${RUNNER_TEMP:-/tmp}/fuzz-new}
summary=${GITHUB_STEP_SUMMARY:-/dev/null}
output=${GITHUB_OUTPUT:-/dev/null}

rm -rf "$stage"
mkdir -p "$stage"
count=0
lines=""
while IFS= read -r -d '' file; do
	mkdir -p "$stage/$(dirname "$file")"
	cp -- "$file" "$stage/$file"
	count=$((count + 1))
	# <pkg>/testdata/fuzz/<FuzzName>/<id>
	id=$(basename "$file")
	fuzz=$(basename "$(dirname "$file")")
	pkg=${file%/testdata/fuzz/*}
	if [ "$pkg" = "$file" ]; then pkg=.; fi
	lines+="go test -run='^${fuzz}/${id}\$' ./${pkg#./}"$'\n'
done < <(git ls-files --others --exclude-standard -z -- '**/testdata/fuzz/**')

if [ "$count" -eq 0 ]; then
	echo "found=false" >>"$output"
	echo "no new fuzz inputs to upload"
	exit 0
fi

echo "found=true" >>"$output"
{
	echo "### New failing fuzz inputs"
	echo
	echo "Artifact \`$name\` (kept 30 days) holds $count new file(s). Put them back at the same paths, then rerun:"
	echo
	echo '```'
	printf '%s' "$lines"
	echo '```'
} >>"$summary"
echo "staged $count new fuzz input(s) for artifact $name"
