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
# contents of the inputs are never printed. Only regular, non-symlink files whose
# path is plain (letters, digits, . _ - /) are taken; anything else is skipped and
# logged. Never fails the job: found= is always written.
set -uo pipefail

name=${1:?usage: fuzz-artifacts.sh ARTIFACT_NAME [STAGE]}
stage=${2:-${RUNNER_TEMP:-/tmp}/fuzz-new}
summary=${GITHUB_STEP_SUMMARY:-/dev/null}
output=${GITHUB_OUTPUT:-/dev/null}

rm -rf "$stage"
mkdir -p "$stage"
count=0
lines=""
plain='^[A-Za-z0-9._/-]+$'
while IFS= read -r -d '' file; do
	if [ -L "$file" ] || [ ! -f "$file" ]; then
		printf 'skip: not a regular file: %q\n' "$file" >&2
		continue
	fi
	if ! [[ $file =~ $plain ]]; then
		printf 'skip: unusual file name: %q\n' "$file" >&2
		continue
	fi
	if ! { mkdir -p -- "$stage/$(dirname -- "$file")" && cp -- "$file" "$stage/$file"; }; then
		printf 'skip: copy failed: %q\n' "$file" >&2
		continue
	fi
	count=$((count + 1))
	# <pkg>/testdata/fuzz/<FuzzName>/<id>
	id=$(basename -- "$file")
	fuzz=$(basename -- "$(dirname -- "$file")")
	case $file in
	testdata/fuzz/*) pkg=. ;;
	*) pkg=${file%/testdata/fuzz/*} ;;
	esac
	lines+="go test -run='^${fuzz}/${id}\$' ./${pkg#./}"$'\n'
done < <(git ls-files --others --exclude-standard -z -- ':(glob)**/testdata/fuzz/**' || true)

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
