#!/bin/bash
# Waits for this commit's CI results on the ci-results branch and summarises them.
W=$(git rev-parse HEAD)
for i in $(seq 1 150); do
  git fetch -q origin ci-results && [ "$(git show FETCH_HEAD:commit.txt)" = "$W" ] && break
  sleep 15
done
[ "$(git show FETCH_HEAD:commit.txt)" = "$W" ] || { echo "no results for $W"; exit 1; }
for n in windows linux macos-arm macos-intel; do
  echo "== $n: $(git show FETCH_HEAD:result-$n/status.txt 2>/dev/null)"
  for l in build clippy test live; do
    git show FETCH_HEAD:result-$n/$l.log 2>/dev/null | grep -E '^error|test result|Finished|FAIL|PASS|SKIP' | head -12 | sed "s/^/$l: /"
  done
done
