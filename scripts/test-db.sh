#!/usr/bin/env bash
# Runs the Rust database test suites on PostgreSQL or MySQL.
#   scripts/test-db.sh pg|mysql|all [cargo test args...]   (`all` runs both servers at once)
# Starts docker/test-databases.yml's service if needed (plus docker/test-databases.tmpfs.yml
# automatically on Linux hosts with >=32 GiB RAM, or via `BACKROOM_TEST_DB_TMPFS=1|0`).
# Without target selectors, runs only the database-using integration binaries (`backroom` `it` +
# `isolated`, `backroom-demo` `it` and `backroom-order-ops` `it`), skipping DB-independent unit
# tests, doctests, CLI mocks, and `trybuild` (`compile_fail`). Pass `--workspace` explicitly to
# run every target.
# Prints how many tests skipped themselves on that database (`SKIP <test>: <reason>`, from
# `only_on!` / `skip_on!`), then drops the scratch databases (`brs_*`) of runs that have ended and
# the slot databases that grew past a cap (`BACKROOM_TEST_DB_SLOT_CAP_MB`, default 512) with no
# session connected. The slot sweep runs only while this run holds `/tmp/backroom-testdb.lock`
# (`BACKROOM_TEST_DB_LOCK`), which concurrent runs on one host share; a caller may take it first
# (`flock /tmp/backroom-testdb.lock scripts/test-db.sh ...`). Concurrent runs against one server
# must also share `TMPDIR`: a slot's lock file lives there, and a slot whose file this run can't see
# could be another run's. `scripts/test-db.sh --self-test` checks which slot databases it would
# drop and when it holds the locks.
set -euo pipefail
cd "$(dirname "$0")/.."

# The slot databases a run fills are the framework's copies of the URL's database, one per test
# thread (`backroom_test_<n>`, `backroom_test_<label>_<n>`), recreated when missing. PostgreSQL
# keeps dead rows, so they grow run after run (enough to fill a tmpfs). Reads `name bytes sessions`
# lines; prints those to drop: a slot past `cap` bytes that no session uses. A connected session
# is a live run, this host's or another's, so its slots stay.
oversized_slots() {
  local cap=$1 name bytes sessions
  while read -r name bytes sessions; do
    [[ $name =~ ^backroom_test(_[a-z0-9_]+)?_[0-9]+$ ]] || continue
    [[ $bytes =~ ^[0-9]+$ && $sessions =~ ^[0-9]+$ ]] || continue
    if (( sessions == 0 && bytes > cap )); then
      echo "$name"
    fi
  done
}

# The key the test framework names a database's slot lock files with: FNV-1a (64-bit, hex) of
# `<driver>:<database>`. Bash's arithmetic wraps at 64 bits as the framework's does.
slot_lock_key() {
  local text=$1 hash=$((0xcbf29ce484222325)) i byte
  for ((i = 0; i < ${#text}; i++)); do
    printf -v byte '%d' "'${text:i:1}"
    hash=$(( (hash ^ byte) * 0x100000001b3 ))
  done
  printf '%016x' "$hash"
}

# The lock concurrent test-db runs share.
run_lock=${BACKROOM_TEST_DB_LOCK:-/tmp/backroom-testdb.lock}

# The descriptor this process inherited on `run_lock` (a caller's `flock <lock> test-db.sh`, or
# `( ... ) 8><lock>`), if any: locking it again succeeds, where a fresh descriptor would wait on
# the caller's own lock.
inherited_lock_fd() {
  local fd target
  [[ -d /proc/$BASHPID/fd ]] || return 1
  for fd in /proc/"$BASHPID"/fd/*; do
    target=$(readlink "$fd" 2>/dev/null) || continue
    if [[ $target == "$run_lock" ]]; then
      echo "${fd##*/}"
      return 0
    fi
  done
  return 1
}

# Takes `run_lock` without waiting, on the inherited descriptor or a new one (`run_lock_fd`); fails
# when another run holds it or it can't be opened (a missing directory).
take_run_lock() {
  if run_lock_fd=$(inherited_lock_fd); then
    flock -n "$run_lock_fd"
    return
  fi
  { exec {run_lock_fd}<>"$run_lock"; } 2>/dev/null || return 1
  flock -n "$run_lock_fd"
}

# Runs `command...` while holding the slot lock file `lock` without waiting: fails, running
# nothing, when the file is missing (the slot isn't this `TMPDIR`'s) or a test holds it.
with_slot_lock() {
  local lock=$1 fd status=0
  shift
  [[ -f $lock ]] || return 1
  { exec {fd}<"$lock"; } 2>/dev/null || return 1
  if flock -n "$fd"; then
    "$@" || status=$?
  else
    status=1
  fi
  exec {fd}<&-
  return "$status"
}

if [[ ${1:-} == --self-test ]]; then
  for pair in "postgres:backroom_test a401869a5388846d" "mysql:backroom_test 785a31f43df68faa"; do
    if [[ $(slot_lock_key "${pair% *}") != "${pair#* }" ]]; then
      echo "test-db.sh --self-test: slot_lock_key ${pair% *} is $(slot_lock_key "${pair% *}"), wanted ${pair#* }" >&2
      exit 1
    fi
  done
  got=$(oversized_slots 1000 <<'LINES'
backroom_test 5000 0
backroom_test_1 5000 0
backroom_test_2 5000 1
backroom_test_3 999 0
backroom_test_demo_essentials_12 1001 0
backroom_test_m15up_unit_1 2000 0
backroom_test_x 5000 0
backroom_testing_1 5000 0
brs_0123abcd_1 5000 0
other_1 5000 0
backroom_test_4 big 0
backroom_test_5 5000
LINES
)
  want=$'backroom_test_1\nbackroom_test_demo_essentials_12\nbackroom_test_m15up_unit_1'
  if [[ $got != "$want" ]]; then
    printf 'test-db.sh --self-test: picked\n%s\nwanted\n%s\n' "$got" "$want" >&2
    exit 1
  fi
  fail() { echo "test-db.sh --self-test: $*" >&2; exit 1; }
  if command -v flock >/dev/null 2>&1; then
    dir=$(mktemp -d)
    trap 'rm -rf "$dir"' EXIT
    run_lock=$dir/run.lock
    ( take_run_lock ) || fail "a free run lock wasn't taken"
    # The holder execs into `sleep`, so killing it releases the lock.
    ( exec {fd}<>"$run_lock"; flock "$fd"; exec sleep 30 ) &
    holder=$!
    for _ in $(seq 50); do
      flock -n "$run_lock" true 2>/dev/null || break
      sleep 0.1
    done
    ( take_run_lock ) && fail "a run lock another process holds was taken"
    # A descriptor the caller opened but didn't lock is no claim on it.
    ( exec {open}<>"$run_lock"; ( take_run_lock ) ) && fail "a run lock another process holds was taken on an inherited descriptor"
    kill "$holder" 2>/dev/null; wait "$holder" 2>/dev/null || true
    # A caller holding it: the inherited descriptor is this run's.
    ( exec {held}<>"$run_lock"; flock -n "$held" || exit 2; ( take_run_lock ) ) || fail "a run lock the caller holds wasn't taken"
    run_lock=$dir/missing/run.lock
    ( take_run_lock ) && fail "a run lock in a missing directory was taken"
    touch "$dir/slot.lock"
    with_slot_lock "$dir/slot.lock" true || fail "a free slot lock wasn't taken"
    with_slot_lock "$dir/none.lock" true && fail "a missing slot lock file was taken"
    with_slot_lock "$dir/gone/slot.lock" true && fail "a slot lock in a missing directory was taken"
    ( exec {fd}<"$dir/slot.lock"; flock "$fd"; exec sleep 30 ) &
    holder=$!
    for _ in $(seq 50); do
      flock -n "$dir/slot.lock" true 2>/dev/null || break
      sleep 0.1
    done
    with_slot_lock "$dir/slot.lock" true && fail "a slot lock a test holds was taken"
    kill "$holder" 2>/dev/null; wait "$holder" 2>/dev/null || true
  else
    echo "test-db.sh --self-test: flock unavailable, the lock checks skipped"
  fi
  echo "test-db.sh --self-test: ok"
  exit 0
fi

which=${1:?pg, mysql or all}
shift || true

use_tmpfs() {
  case "${BACKROOM_TEST_DB_TMPFS:-auto}" in
    1|true|yes) return 0 ;;
    0|false|no) return 1 ;;
    auto)
      [[ "$(uname -s)" == Linux && -r /proc/meminfo ]] || return 1
      local mem_kb
      mem_kb=$(awk '/^MemTotal:/ { print $2 }' /proc/meminfo)
      (( mem_kb >= 32000000 ))
      ;;
    *) return 1 ;;
  esac
}

compose=(docker compose -f docker/test-databases.yml)
if use_tmpfs; then
  compose+=(-f docker/test-databases.tmpfs.yml)
fi

# Default cargo test target selectors when the caller didn't pass any package/target selector.
has_selector() {
  local arg
  for arg in "$@"; do
    case "$arg" in
      --) return 1 ;;
      -p|--package|--workspace|--all|--test|--tests|--lib|--bin|--bins|--doc|--all-targets)
        return 0
        ;;
      -p=*|--package=*|--test=*|--bin=*)
        return 0
        ;;
    esac
  done
  return 1
}

default_targets=(-p backroom)
for entry in crates/backroom/tests/it_*.rs; do
  default_targets+=(--test "$(basename "$entry" .rs)")
done
default_targets+=(--test isolated -p backroom-demo --test it -p backroom-order-ops --test it)

# Scratch databases whose run's lock file names a dead process. Others are kept: a
# live run, or another host's, may own them. Streams all DROP statements through a single client
# session (Postgres forbids DROP DATABASE inside a single `-c` multi-statement transaction).
sweep() {
  local service=$1 names
  if [[ $service == postgres ]]; then
    names=$("${compose[@]}" exec -T postgres psql -X -U backroom -d postgres -Atc \
      "SELECT datname FROM pg_database WHERE datname LIKE 'brs\_%'")
  else
    names=$("${compose[@]}" exec -T mysql mysql -uroot -pbackroom -N -e \
      "SELECT schema_name FROM information_schema.schemata WHERE schema_name LIKE 'brs\_%'" 2>/dev/null)
  fi
  # A `ps` without `-p` would call every run dead: sweep nothing then.
  ps -p $$ >/dev/null 2>&1 || { echo "== $service: ps -p unavailable, no sweep"; return; }
  local sql="" dropped=0
  local -a dead_locks=()
  for name in $names; do
    [[ $name =~ ^brs_[0-9a-f]{8}_[0-9]+$ ]] || continue
    local run=${name#brs_}
    run=${run%%_*}
    local lock=${TMPDIR:-/tmp}/brs_$run.pid
    [[ -f $lock ]] || continue
    local pid
    pid=$(cat "$lock" 2>/dev/null) || continue
    [[ $pid =~ ^[0-9]+$ ]] || continue
    # `ps -p`, not `kill -0`: the latter also fails for another user's live run.
    ps -p "$pid" >/dev/null 2>&1 && continue
    if [[ $service == postgres ]]; then
      sql+="DROP DATABASE IF EXISTS \"$name\" WITH (FORCE);"$'\n'
    else
      sql+="DROP DATABASE IF EXISTS \`$name\`;"$'\n'
    fi
    dead_locks+=("$lock")
    dropped=$((dropped + 1))
  done
  if (( dropped > 0 )); then
    local sweep_rc=0
    if [[ $service == postgres ]]; then
      printf '%s' "$sql" | "${compose[@]}" exec -T postgres psql -X -v ON_ERROR_STOP=1 -U backroom -d postgres -q >/dev/null || sweep_rc=$?
    else
      printf '%s' "$sql" | "${compose[@]}" exec -T mysql mysql -uroot -pbackroom >/dev/null 2>&1 || sweep_rc=$?
    fi
    if (( sweep_rc != 0 )); then
      echo "== $service: sweep failed (exit $sweep_rc) after preparing $dropped drops" >&2
      return "$sweep_rc"
    fi
    rm -f "${dead_locks[@]}" 2>/dev/null || true
  fi
  echo "== $service: dropped $dropped scratch databases"
}

# The sessions connected to the database `name` on `service`, as a number.
slot_sessions() {
  local service=$1 name=$2
  if [[ $service == postgres ]]; then
    "${compose[@]}" exec -T postgres psql -X -U backroom -d postgres -At -c \
      "SELECT count(*) FROM pg_stat_activity WHERE datname = '$name'"
  else
    "${compose[@]}" exec -T mysql mysql -uroot -pbackroom -N -B -e \
      "SELECT COUNT(*) FROM information_schema.processlist WHERE db = '$name'" 2>/dev/null
  fi
}

# Drops the slot database `name` on `service` if no session is connected to it now: a run that
# took the slot since it was listed keeps it (MySQL drops a database in use).
drop_idle_slot() {
  local service=$1 name=$2 sessions
  sessions=$(slot_sessions "$service" "$name") || return 1
  [[ $sessions =~ ^[[:space:]]*0[[:space:]]*$ ]] || return 1
  if [[ $service == postgres ]]; then
    "${compose[@]}" exec -T postgres psql -X -U backroom -d postgres -q -c "DROP DATABASE IF EXISTS \"$name\"" >/dev/null 2>&1
  else
    "${compose[@]}" exec -T mysql mysql -uroot -pbackroom -e "DROP DATABASE IF EXISTS \`$name\`" >/dev/null 2>&1
  fi
}

# Drops the slot databases [`oversized_slots`] picks on `service`, one statement each, so one that
# a session joined meanwhile fails alone (PostgreSQL refuses to drop a database in use). It runs
# only while this run holds `run_lock`, so two test-db runs never sweep each other's slots. Each
# drop holds the slot's own lock, the file the test framework locks while a test uses the slot, and
# checks again that no session is connected, so a run never loses a slot it holds. As with `brs_*`,
# a slot whose lock file isn't in this run's temporary directory belongs to runs this script can't
# see (another `TMPDIR`), so it is kept. A slot dropped while free is rebuilt by the next test that
# takes it.
sweep_slots() {
  local service=$1 cap=$(( ${BACKROOM_TEST_DB_SLOT_CAP_MB:-512} * 1024 * 1024 )) lines names name dropped=0
  if ! command -v flock >/dev/null 2>&1; then
    echo "== $service: flock unavailable, no slot sweep"
    return
  fi
  local run_lock_fd
  if ! take_run_lock; then
    echo "== $service: $run_lock is held by another run (or can't be opened), no slot sweep"
    return
  fi
  local locks=${TMPDIR:-/tmp}/laravel-rust-test-databases key
  key=$(slot_lock_key "$service:backroom_test")
  if [[ $service == postgres ]]; then
    lines=$("${compose[@]}" exec -T postgres psql -X -U backroom -d postgres -AtF ' ' -c \
      "SELECT d.datname, pg_database_size(d.datname),
              (SELECT count(*) FROM pg_stat_activity a WHERE a.datname = d.datname)
         FROM pg_database d WHERE d.datname LIKE 'backroom\_test\_%'")
  else
    lines=$("${compose[@]}" exec -T mysql mysql -uroot -pbackroom -N -B -e \
      "SELECT s.schema_name, COALESCE(SUM(t.data_length + t.index_length + t.data_free), 0),
              (SELECT COUNT(*) FROM information_schema.processlist p WHERE p.db = s.schema_name)
         FROM information_schema.schemata s
         LEFT JOIN information_schema.tables t ON t.table_schema = s.schema_name
        WHERE s.schema_name LIKE 'backroom\_test\_%' GROUP BY s.schema_name" 2>/dev/null | tr '\t' ' ')
  fi
  names=$(oversized_slots "$cap" <<<"$lines")
  for name in $names; do
    with_slot_lock "$locks/$key-${name#backroom_test_}.lock" drop_idle_slot "$service" "$name" \
      && dropped=$((dropped + 1))
  done
  echo "== $service: dropped $dropped oversized slot databases"
}

build_args() {
  local -a out=("$@")
  if ! has_selector "${out[@]}"; then
    out=("${default_targets[@]}" "${out[@]}")
  fi
  printf '%s\0' "${out[@]}"
}

run() {
  local service=$1 url=$2
  shift 2
  "${compose[@]}" up -d --wait "$service" >/dev/null
  echo "== $service"
  local -a args=()
  while IFS= read -r -d '' item; do
    args+=("$item")
  done < <(build_args "$@")
  # Keep passing tests' output, so their SKIP lines can be counted.
  if printf '%s\n' "${args[@]}" | grep -qx -- '--'; then
    args+=(--show-output)
  else
    args+=(-- --show-output)
  fi
  local log status
  log=$(mktemp)
  set +e
  BACKROOM_TEST_DATABASE_URL=$url cargo test "${args[@]}" >"$log" 2>&1
  status=$?
  set -e
  grep -E '^test result|^test .* FAILED$|^error' "$log" || true
  # Why they failed: the log is gone after this.
  (( status != 0 )) && sed -n '/^failures:$/,/^test result/p' "$log"
  echo "== $service: $(grep -c '^SKIP ' "$log" || true) skipped"
  rm -f "$log"
  local sweep_status=0
  sweep "$service" || sweep_status=$?
  sweep_slots "$service" || sweep_status=$?
  (( status != 0 )) && return "$status"
  return "$sweep_status"
}

# A reply that breaks the wire contract is also written to a file, so a test that never checks a
# status can't hide one: start from an empty file, and fail the run if it isn't empty at the end.
# A BACKROOM_WIRE_CONTRACT left over from a report run would turn enforcing off, so the servers'
# runs never inherit it.
unset BACKROOM_WIRE_CONTRACT
scripts/wire-contract.sh clear
trap 'rc=$?; scripts/wire-contract.sh check || rc=1; exit $rc' EXIT

pg=postgres://backroom:backroom@127.0.0.1:55432/backroom_test
mysql=mysql://root:backroom@127.0.0.1:53306/backroom_test
case $which in
  pg) run postgres "$pg" "$@" ;;
  mysql) run mysql "$mysql" "$@" ;;
  all)
    # Build once, then run both servers at the same time: the binaries are the same, and each
    # run's output is printed when it ends.
    args=()
    while IFS= read -r -d '' item; do
      args+=("$item")
    done < <(build_args "$@")
    cargo test --no-run "${args[@]}" >/dev/null 2>&1 || cargo test --no-run "${args[@]}"
    pg_log=$(mktemp) mysql_log=$(mktemp)
    run postgres "$pg" "$@" >"$pg_log" 2>&1 & pg_pid=$!
    run mysql "$mysql" "$@" >"$mysql_log" 2>&1 & mysql_pid=$!
    status=0
    wait "$pg_pid" || status=$?
    cat "$pg_log"
    wait "$mysql_pid" || status=$?
    cat "$mysql_log"
    rm -f "$pg_log" "$mysql_log"
    exit "$status"
    ;;
  *) echo "pg, mysql or all" >&2; exit 2 ;;
esac
