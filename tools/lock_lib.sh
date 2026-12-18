# Lock helpers for the tools scripts, ported from pfp's tools/worktree_lib.sh (take_lock and
# release_lock, unchanged so both repos write and read the same lock format). Source it; it
# defines functions only.

# Takes the lock directory LOCK with an atomic mkdir and writes one file per NAME=VALUE argument
# into it (give pid=$$ first). Returns 1 when another run holds it: prints "PREFIX: another NOUN
# holds the lock LOCK: pid P, name value, ..." and, when that pid is no longer running, the exact
# rm -r command. A held lock is never taken over or removed, a stale one included.
take_lock() {
	local prefix=$1 noun=$2 lock=$3 pair name pid desc=""
	shift 3
	if mkdir "$lock" 2> /dev/null; then
		for pair in "$@"; do printf '%s\n' "${pair#*=}" > "$lock/${pair%%=*}"; done
		return 0
	fi
	pid=$(cat "$lock/pid" 2> /dev/null)
	for pair in "$@"; do
		name=${pair%%=*}
		[ "$name" = pid ] || desc="$desc, $name $(cat "$lock/$name" 2> /dev/null)"
	done
	echo "$prefix: another $noun holds the lock $lock: pid ${pid:-?}$desc"
	if [ -n "$pid" ] && ! ps -p "$pid" > /dev/null 2>&1; then
		echo "$prefix: pid $pid is no longer running. If no $noun is in progress, remove the lock with:"
		printf '  rm -r %q\n' "$lock"
	fi
	return 1
}

# Releases a lock this run took with take_lock: removes the named files, then the directory.
# Call it only for a lock this run created.
release_lock() {
	local lock=$1 name
	shift
	for name in "$@"; do rm -f "$lock/$name"; done
	rmdir "$lock"
}
