#!/bin/sh
# Self-test for the sound generator (make check-sounds): two runs of tools/gen_sounds.py into
# build/sounds-check/ write the same bytes, and those bytes are the committed assets/audio/*.wav,
# so the committed sounds are exactly what the script makes. Run from the project root.

set -u
out=build/sounds-check
rm -rf build/sounds-check
mkdir -p "$out" || exit 1
python3 tools/gen_sounds.py "$out/a" && python3 tools/gen_sounds.py "$out/b" || {
	echo "check-sounds: tools/gen_sounds.py failed"
	exit 1
}
n=0
for f in "$out"/a/*.wav; do
	name=$(basename "$f")
	n=$((n + 1))
	cmp -s "$f" "$out/b/$name" || {
		echo "check-sounds: $name differs between two runs"
		exit 1
	}
	cmp -s "$f" "assets/audio/$name" || {
		echo "check-sounds: assets/audio/$name is not what tools/gen_sounds.py writes (make sounds)"
		exit 1
	}
done
committed=$(ls assets/audio/*.wav | wc -l | tr -d ' ')
[ "$committed" -eq "$n" ] || {
	echo "check-sounds: assets/audio has $committed WAVs, the script writes $n"
	exit 1
}
rm -rf build/sounds-check
echo "check-sounds: $n sounds, deterministic and as committed"
