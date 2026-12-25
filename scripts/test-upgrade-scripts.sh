#!/usr/bin/env bash
# Tests how scripts/upgrade-test and scripts/compat handle their scratch, their baseline checkout
# and their reports, with a stand-in `cargo` (nothing is built or run) under a private
# BACKROOM_SCRATCH:
#
#     scripts/test-upgrade-scripts.sh     # VERBOSE=1 prints each case's output
#
# Everything runs in a synthetic git repository under its scratch, so no case depends on this
# repository's history: a copy of this checkout's tracked files (and its built bundle), committed
# three times. Commit A pins the previous laravel-rust release, commit B this checkout's pin, and
# commit C (HEAD) records A as the upgrade baseline and B as the compatibility baseline. The pins
# come from the workspace's Cargo.toml.
set -euo pipefail
live=$(cd "$(dirname "$0")/.." && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
export BACKROOM_SCRATCH=$work/scratch TMPDIR=$work/tmp
mkdir -p "$BACKROOM_SCRATCH" "$TMPDIR" "$work/bin"

# The pins: this checkout's exact laravel-rust pin, and the release before it.
pin=$(python3 -I -c 'import sys, tomllib; print(tomllib.load(open(sys.argv[1], "rb"))["workspace"]["dependencies"]["laravel-rust"]["version"])' "$live/Cargo.toml")
[[ $pin =~ ^=([0-9]+)\.([0-9]+)\.([0-9]+)$ ]] || { echo "test-upgrade-scripts: the workspace's laravel-rust pin ($pin) isn't exact" >&2; exit 2; }
cur=${pin#=}
if (( BASH_REMATCH[2] > 0 )); then
  prev=${BASH_REMATCH[1]}.$((BASH_REMATCH[2] - 1)).${BASH_REMATCH[3]}
else
  prev=$((BASH_REMATCH[1] - 1)).${BASH_REMATCH[2]}.${BASH_REMATCH[3]}
fi

# The synthetic repository.
root=$work/repo
mkdir -p "$root"
git -C "$live" ls-files -z | (cd "$live" && tar --null -T - -cf -) | tar -xf - -C "$root"
for built in dist dist-compressed; do
  [[ -d $live/crates/backroom/$built ]] && cp -R "$live/crates/backroom/$built/." "$root/crates/backroom/$built/"
done
g() { git -C "$root" -c user.name=test -c user.email=test@example.invalid "$@"; }
g init -q
repin() { # <from> <to>: the workspace's and the fixture app's laravel-rust pin
  sed -i.bak "s/laravel-rust\(.*\)version = \"=$1\"/laravel-rust\1version = \"=$2\"/" \
    "$root/Cargo.toml" "$root/fixtures/downstream-app/Cargo.toml"
  rm -f "$root/Cargo.toml.bak" "$root/fixtures/downstream-app/Cargo.toml.bak"
}
repin "$cur" "$prev"
g add -A && g commit -q -m "A: the previous upstream pin"
sha=$(g rev-parse HEAD)
repin "$prev" "$cur"
g add -A && g commit -q -m "B: the current upstream pin"
same=$(g rev-parse HEAD)
echo "$sha" >"$root/fixtures/downstream-app/BASELINE"
echo "$same" >"$root/fixtures/downstream-app/COMPAT_BASELINE"
# The breaks the real repository accepted since its last release don't occur in this one.
: >"$root/fixtures/downstream-app/COMPAT_ACCEPTED"
echo "// a change after the release" >>"$root/fixtures/downstream-app/src/lib.rs"
g add -A && g commit -q -m "C: the checkout under test"
state=$BACKROOM_SCRATCH/backroom-upgrade/$sha/sqlite
baseline=$BACKROOM_SCRATCH/backroom-baseline/$sha
calls=$work/calls

# The stand-in: `generate` writes what a generation leaves (or, with FAKE_GENERATE_FAIL, stops after
# items.json); `upgrade` writes $FAKE_REPORT as upgrade.txt (`none`: no report); `replay` writes
# $FAKE_REPLAY as replay.txt (unset: no replay). Every call is logged. `semver-checks` isn't
# installed.
cat >"$work/bin/cargo" <<'EOF'
#!/usr/bin/env bash
echo "$*" >>"$FAKE_CALLS"
case " $* " in
  *" semver-checks --version "*) exit "${FAKE_SEMVER:-101}" ;;
  *" semver-checks "*) exit "${FAKE_BREAK:-0}" ;;
  *" check "*) exit "${FAKE_COMPILE:-0}" ;;
  *" generate "*)
    mkdir -p "$UPGRADE_STATE/requests"
    echo '[]' >"$UPGRADE_STATE/items.json"
    [[ -n ${FAKE_GENERATE_FAIL:-} ]] && exit 101
    touch "$UPGRADE_STATE/db.sqlite"
    echo '[]' >"$UPGRADE_STATE/requests/events.json"
    ;;
  *" upgrade "*)
    [[ ${FAKE_REPORT-none} == none ]] || printf '%s' "$FAKE_REPORT" >"$UPGRADE_STATE/upgrade.txt"
    ;;
  *" replay "*)
    [[ -z ${FAKE_REPLAY+set} ]] || printf '%s' "$FAKE_REPLAY" >"$UPGRADE_STATE/replay.txt"
    ;;
esac
exit 0
EOF
chmod +x "$work/bin/cargo"
export PATH="$work/bin:$PATH" FAKE_CALLS=$calls

failures=0
count=0
# case_ NAME EXPECTED-EXIT COMMAND...: runs COMMAND, keeping its output in $out.
case_() {
  local name=$1 expected=$2 code=0
  shift 2
  count=$((count + 1))
  out=$("$@" 2>&1) || code=$?
  if [[ $code != "$expected" ]]; then
    failures=$((failures + 1))
    echo "FAIL $name: exit $code, expected $expected"
    printf '%s\n' "$out" | sed 's/^/       /'
  elif [[ -n ${VERBOSE:-} ]]; then
    echo "ok   $name"
    printf '%s\n' "$out" | sed 's/^/       /'
  fi
}
# check NAME CONDITION...: a condition on the state a case left.
check() {
  local name=$1
  shift
  count=$((count + 1))
  if ! "$@"; then
    failures=$((failures + 1))
    echo "FAIL $name"
    printf '%s\n' "$out" | sed 's/^/       /'
  fi
}
# skip NAME COUNT REASON: cases this checkout can't run, counted and named in the summary.
skipped=0
skips=()
skip() {
  skipped=$((skipped + $2))
  skips+=("$1 ($2 checks): $3")
  echo "skip $1 ($2 checks): $3"
}
upgrade() { "$root/scripts/upgrade-test" "$sha" sqlite; }
generations() { grep -c ' generate ' "$calls" || true; }
pass=$'PASS preflight before migrate\nPASS a (normal)\nPASS b (normal)\n'

# The scratch root: nothing goes to the default places.
FAKE_REPORT=$pass case_ "a passing upgrade passes" 0 upgrade
check "the baseline is checked out under BACKROOM_SCRATCH" test -d "$baseline/fixtures"
check "the state is under BACKROOM_SCRATCH" test -f "$state/complete"
check "the baseline lock is under BACKROOM_SCRATCH" test -f "$BACKROOM_SCRATCH/backroom-baseline.lock"

# The report: missing, empty, or with a line that isn't a pass.
FAKE_REPORT=$'PASS a (normal)\n' case_ "a missing preflight proof fails" 1 upgrade
FAKE_REPORT=$'PASS preflight before migrate\n' case_ "a proof without items fails" 1 upgrade
FAKE_REPORT=none case_ "no report fails" 1 upgrade
FAKE_REPORT="" case_ "an empty report fails" 1 upgrade
FAKE_REPORT=$'PASS a (normal)\nFAIL b (normal): wrong\n' case_ "a failed item fails" 1 upgrade
FAKE_REPORT=$'PASS a (normal)\nsomething else\n' case_ "a line that isn't a pass fails" 1 upgrade

# A generation cut short is made again; a complete one is reused.
rm -f "$state/complete"
before=$(generations)
FAKE_GENERATE_FAIL=1 FAKE_REPORT=$pass case_ "a failed generation fails" 1 upgrade
check "a failed generation isn't marked complete" test ! -f "$state/complete"
FAKE_REPORT=$pass case_ "the next run generates again" 0 upgrade
check "and generated" test "$(generations)" -eq $((before + 2))
FAKE_REPORT=$pass case_ "a complete generation is reused" 0 upgrade
check "without generating" test "$(generations)" -eq $((before + 2))

# A baseline checkout whose directory was deleted is pruned and made again.
rm -rf "$baseline"
FAKE_REPORT=$pass case_ "a deleted baseline checkout is made again" 0 upgrade
check "it is back" test -d "$baseline/fixtures"

# A bundle link that points nowhere is replaced by a copy (when this checkout has a bundle).
if [[ -d $root/crates/backroom/dist/app && -d $baseline/crates/backroom/dist ]]; then
  rm -rf "$baseline/crates/backroom/dist/app"
  ln -s "$work/gone" "$baseline/crates/backroom/dist/app"
  FAKE_REPORT=$pass case_ "a dangling bundle link is replaced" 0 upgrade
  check "by a copy" test -d "$baseline/crates/backroom/dist/app" -a ! -L "$baseline/crates/backroom/dist/app"
else
  skip "a dangling bundle link" 2 "no built bundle in crates/backroom/dist (run cd ui && npm run build)"
fi

# The distribution manifest is a file: a baseline without it gets a copy of this checkout's (the
# generator reads the kit by it).
if [[ -f $root/crates/backroom/dist/distribution.json && -d $baseline/crates/backroom/dist ]]; then
  rm -f "$baseline/crates/backroom/dist/distribution.json"
  FAKE_REPORT=$pass case_ "a missing distribution manifest is copied" 0 upgrade
  check "as a file" test -f "$baseline/crates/backroom/dist/distribution.json" -a ! -L "$baseline/crates/backroom/dist/distribution.json"
  check "with this checkout's bytes" cmp -s "$root/crates/backroom/dist/distribution.json" "$baseline/crates/backroom/dist/distribution.json"
else
  skip "a missing distribution manifest" 3 "no crates/backroom/dist/distribution.json (run cd ui && npm run build)"
fi

if [[ -d $root/crates/backroom/dist-compressed/app ]]; then
  rm -rf "$baseline/crates/backroom/dist-compressed/app"
  FAKE_REPORT=$pass case_ "missing compressed siblings are repaired" 0 upgrade
  check "the compressed files match" diff -qr "$root/crates/backroom/dist-compressed/app" "$baseline/crates/backroom/dist-compressed/app"
fi

# A directory that holds another commit isn't reused.
other=$BACKROOM_SCRATCH/other
git -C "$root" worktree add --quiet --detach "$other" "$sha"
case_ "a checkout of another commit is refused" 1 "$root/scripts/baseline-worktree" "$root" "$other" "$same"
git -C "$root" worktree remove --force "$other"

# compat: one run at a time.
flock "$BACKROOM_SCRATCH/backroom-compat.lock" sleep 3 &
sleep 1 # (the lock is taken)
case_ "compat waits for another run" 0 "$root/scripts/compat" "$sha"
check "and says so" grep -q "waiting for another run" <<<"$out"
wait

# compat's Requests section: the recording's facts, and the replay's lines tallied per event.
compat() { "$root/scripts/compat" "$sha"; }
requests() { sed -n '/^== Requests/,/^== /p' <<<"$out"; }
summary() { grep '^== Summary' <<<"$out"; }
events=$state/requests/events.json
cp "$events" "$work/events.json"
echo '[{"label":"a"},{"label":"b"}]' >"$events"
FAKE_REPLAY=$'info   recorded without facts: request compatibility only\nok     #0 a\nok     #1 b\n' \
  case_ "compat replays a recording without facts" 0 compat
check "its header counts no facts" grep -q '^== Requests (2 events, 0 facts, baseline client' <<<"$out"
check "it says the replay checks requests only" grep -q '^info   recorded without facts: request compatibility only' <<<"$(requests)"
check "and finds no break in requests" eval '! grep -q "(requests)" <<<"$(summary)"'
echo '[{"label":"a","facts":[{"at":"/data/id","is":"1"}]},{"label":"b","facts":[{"at":"/data","len":1},{"at":"/data/0/status","is":"pending"}]}]' >"$events"
FAKE_REPLAY=$'ok     #0 a\nBREAK  #1 b: 2 facts failed: /data len 1: found 2; /data/0/status is pending: found delivered\n' \
  case_ "compat replays a recording with facts" 0 compat
check "its header counts the facts" grep -q '^== Requests (2 events, 3 facts, baseline client' <<<"$out"
check "without the request-compatibility line" eval '! grep -q "request compatibility only" <<<"$out"'
check "it prints the failed facts" grep -q '^BREAK  #1 b: 2 facts failed' <<<"$(requests)"
check "an event whose two facts failed is one break" grep -qE '[(, ]1 \(requests\)' <<<"$(summary)"
check "with the passing events counted" grep -q '^ok     1/2' <<<"$(requests)"
cp "$work/events.json" "$events"

check "different upstream pins skip just the old fixture" grep -q "^skip (upstream pin $prev→$cur)" <<<"$out"
release=$(cat "$root/fixtures/downstream-app/COMPAT_BASELINE")
check "the release baseline is the same-pin commit" test "$release" = "$same"
FAKE_SEMVER=0 FAKE_REPLAY="ok" case_ "strict defaults to the release comparison" 0 "$root/scripts/compat" --strict
check "prints the resolved release baseline" grep -q "baseline: $release" <<<"$out"
check "same pins compile" grep -q "fixture app compiles" <<<"$out"
FAKE_SEMVER=0 FAKE_REPLAY="ok" FAKE_COMPILE=1 case_ "strict fails on same-pin compile failure" 1 "$root/scripts/compat" --strict
FAKE_SEMVER=0 FAKE_REPLAY="ok" FAKE_BREAK=1 case_ "strict fails on semver breaks" 1 "$root/scripts/compat" --strict
accepted=$root/fixtures/downstream-app/COMPAT_ACCEPTED
broken=$'BREAK  #1 b: 2 facts failed\nok     1/2\n'
printf '# meant\n\n#1 b: 2 facts failed\n' >"$accepted"
FAKE_SEMVER=0 FAKE_REPLAY=$broken case_ "strict passes over a break that is accepted" 0 "$root/scripts/compat" --strict
check "and counts it" grep -q '^== Summary: 0 breaks, 1 accepted' <<<"$out"
FAKE_SEMVER=0 FAKE_REPLAY=$broken case_ "an explicit ref accepts nothing" 1 "$root/scripts/compat" --strict "$release"
FAKE_SEMVER=0 FAKE_REPLAY="ok" case_ "strict fails on an accepted break that doesn't occur" 1 "$root/scripts/compat" --strict
check "and names it" grep -q '^  #1 b: 2 facts failed$' <<<"$out"
printf '#1 b\n' >"$accepted"
FAKE_SEMVER=0 FAKE_REPLAY=$broken case_ "a part of a break's text accepts nothing" 1 "$root/scripts/compat" --strict
rm "$accepted"
FAKE_REPLAY="ok" case_ "strict requires semver tooling" 1 "$root/scripts/compat" --strict
case_ "an unknown explicit ref fails" 2 "$root/scripts/compat" --strict no-such-commit
BACKROOM_SCRATCH="$work/not-yet/scratch" case_ "compat creates a scratch directory that doesn't exist yet" 2 \
  "$root/scripts/compat" no-such-commit
check "and gets as far as the ref" grep -q "isn't a commit here" <<<"$out"
check "release checkout is clean" test -z "$(git -C "$BACKROOM_SCRATCH/backroom-baseline/$release" status --porcelain)"

# Missing tools: a PATH with everything but python3 and flock.
mkdir -p "$work/bare"
IFS=: read -ra dirs <<<"$PATH"
for dir in "${dirs[@]}"; do
  for tool in "$dir"/*; do
    name=${tool##*/}
    [[ -x $tool && ! -e $work/bare/$name && $name != python3* && $name != flock ]] && ln -s "$tool" "$work/bare/$name"
  done
done
case_ "compat reports without python3 and flock" 0 env PATH="$work/bare" "$root/scripts/compat" "$sha"
check "listing what didn't run" grep -q "not run: responses, requests, rust api" <<<"$out"
case_ "compat --strict fails without them" 1 env PATH="$work/bare" "$root/scripts/compat" --strict "$sha"
case_ "upgrade-test refuses without flock" 2 env PATH="$work/bare" "$root/scripts/upgrade-test" "$sha" sqlite
rm "$work/bare/git"
case_ "compat reports without git" 0 env PATH="$work/bare" "$root/scripts/compat" "$sha"
check "and runs nothing" grep -q "nothing could run" <<<"$out"

if (( skipped )); then
  echo "test-upgrade-scripts: $((count - failures))/$count passed, $skipped skipped:"
  printf '  %s\n' "${skips[@]}"
else
  echo "test-upgrade-scripts: $((count - failures))/$count passed"
fi
(( failures == 0 ))
