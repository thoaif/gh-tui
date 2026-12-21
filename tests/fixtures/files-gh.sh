#!/bin/sh
set -eu
dir=$GH_TUI_TEST_FILES
printf '%s\n' "$*" >> "$dir/calls"
case "$*" in
  *unmarkFileAsViewed*) printf '%s\n' '{"data":{"unmarkFileAsViewed":{"clientMutationId":null}}}' ;;
  *markFileAsViewed*)
    if test -f "$dir/deny"; then printf '%s\n' 'No permission' >&2; exit 1; fi
    printf '%s\n' '{"data":{"markFileAsViewed":{"clientMutationId":null}}}' ;;
  *"query Revision"*)
    if test -f "$dir/moved"; then cat "$dir/moved"
    elif test -f "$dir/info"; then cat "$dir/info"
    else cat tests/fixtures/pull-104-info.json; fi ;;
  *viewerViewedState*)
    if test -f "$dir/info"; then cat "$dir/info"; else cat tests/fixtures/pull-104-info.json; fi ;;
  *pulls/104/files*)
    if test -f "$dir/files"; then cat "$dir/files"; else cat tests/fixtures/pull-104-files.json; fi ;;
  *compare/2222222*...aaaaaaa*)
    if test -f "$dir/diverged"; then
      printf '%s\n' '{"status":"diverged","total_commits":1,"files":[]}'
    else
      printf '%s\n' '{"status":"ahead","total_commits":1,"files":[{"filename":"src/tracker/cache.rs","status":"modified","additions":1,"deletions":1,"patch":"@@ -31 +31 @@\n-        frame.gain\n+        frame.exposure_us"}]}'
    fi ;;
  *commits/1111111*)
    printf '%s\n' '{"sha":"1111111111111111111111111111111111111111","parents":[],"files":[{"filename":"src/tracker/cache.rs","status":"added","additions":1,"deletions":0,"patch":"@@ -0,0 +31 @@\n+fn first() {}"}]}' ;;
  *) printf '%s\n' "Unexpected gh call: $*" >&2; exit 1 ;;
esac
