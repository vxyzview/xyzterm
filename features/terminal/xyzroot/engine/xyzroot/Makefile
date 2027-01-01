# xyzroot build
#
#   make                 build the host binary (build/host/xyzroot)
#   make test            build and run unit + end-to-end tests
#   make android NDK=... build both Android ABIs (arm64-v8a, x86_64; needs the NDK)
#   make clean
#
# Android builds are produced by android-build.sh into
# build/android/jniLibs/<abi>/libxyzroot.so.
# Clang/LLVM is the supported toolchain; override CC/LDFLAGS on the make
# command line only for debugging.
CC      = clang
CFLAGS  ?= -O3 -g -std=gnu23 -Wall -Wextra -Werror \
           -Wdeprecated-declarations \
           -fno-strict-aliasing -fno-omit-frame-pointer \
           -flto -fno-plt
LDFLAGS = -fuse-ld=lld
SRC     := $(sort $(wildcard src/*.c))
HDR     := $(wildcard src/*.h)
HOST_OUT := build/host/xyzroot
UNIT_OUT := build/host/test_filter build/host/test_path

.PHONY: all host test unit android clean
all: host
host: $(HOST_OUT)
unit: $(UNIT_OUT)

$(HOST_OUT): $(SRC) $(HDR)
	@mkdir -p $(dir $@)
	$(CC) $(CFLAGS) -o $@ $(SRC) $(LDFLAGS)

build/host/test_filter: tests/unit/test_filter.c src/filter.c src/syscalls.c $(HDR)
	@mkdir -p $(dir $@)
	$(CC) $(CFLAGS) -Isrc -o $@ tests/unit/test_filter.c src/filter.c src/syscalls.c $(LDFLAGS)
build/host/test_path: tests/unit/test_path.c src/path.c $(HDR)
	@mkdir -p $(dir $@)
	$(CC) $(CFLAGS) -Isrc -o $@ tests/unit/test_path.c src/path.c $(LDFLAGS)

test: $(HOST_OUT) $(UNIT_OUT)
	build/host/test_filter
	build/host/test_path
	tests/run-tests.sh "$(abspath $(HOST_OUT))"

android:
	./android-build.sh "$${NDK:?set NDK to the Android NDK directory}" \
		build/android/jniLibs
clean:
	rm -rf build
