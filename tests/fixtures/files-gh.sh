#!/bin/sh
set -eu
dir=$GH_TUI_TEST_FILES
echo "$*" >> "$dir/calls"
case "$*" in
  *unmarkFileAsViewed*) echo '{"data":{"unmarkFileAsViewed":{"clientMutationId":null}}}' ;;
  *markFileAsViewed*)
    if test -f "$dir/deny"; then echo 'No permission' >&2; exit 1; fi
    echo '{"data":{"markFileAsViewed":{"clientMutationId":null}}}' ;;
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
      echo '{"status":"diverged","total_commits":1,"files":[]}'
    else
      echo '{"status":"ahead","total_commits":1,"files":[{"filename":"src/tracker/cache.rs","status":"modified","additions":1,"deletions":1,"patch":"@@ -31 +31 @@\n-        frame.gain\n+        frame.exposure_us"}]}'
    fi ;;
  *commits/1111111*)
    echo '{"sha":"1111111111111111111111111111111111111111","parents":[],"files":[{"filename":"src/tracker/cache.rs","status":"added","additions":1,"deletions":0,"patch":"@@ -0,0 +31 @@\n+fn first() {}"}]}' ;;
  *) echo "Unexpected gh call: $*" >&2; exit 1 ;;
esac
