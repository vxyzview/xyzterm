#!/bin/sh
# A cc stand-in that links with rust-lld, for a target whose libc is not
# installed: the freestanding proot loader needs no libc, and the Android NDK
# builds use lld too. rustc passes the flags a compiler driver understands,
# so the -Wl, lists are unpacked and the driver-only flags are dropped.
#
# RUST_LLD is the path of rust-lld (in the Rust toolchain, under
# lib/rustlib/<host>/bin/).
set -eu
lld="${RUST_LLD:?set RUST_LLD to the rust-lld path}"
args=""
for a in "$@"; do
	case "$a" in
	-nodefaultlibs) ;;
	# Driver-only target flags: lld picks the emulation from the objects.
	-march=* | -mfloat-abi=* | -mfpu=* | -mthumb) ;;
	# clang's unused-argument suppression (loader-rs passes it because rustc
	# forces -pie for Android targets); lld has no such warning to silence.
	-Wno-unused-command-line-argument) ;;
	-Wl,*)
		rest=${a#-Wl,}
		old_ifs=$IFS
		IFS=,
		for x in $rest; do args="$args $x"; done
		IFS=$old_ifs
		;;
	*) args="$args $a" ;;
	esac
done
# The arguments were assembled word by word above.
# shellcheck disable=SC2086
exec "$lld" -flavor gnu $args
