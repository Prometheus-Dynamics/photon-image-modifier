# The PhotonVision 2027 dependency prefetch: Gradle and pnpm, resolved with network into byte-stable trees that the
# jar build (../build/Makefile) uses offline. Gaia runs it as the component's [prefetch] step (builder make,
# network = true), locked as a fixed digest; $(OUT) is mounted read-only at /deps/prefetch in the jar build.
#
# Output (under $(OUT)):
#   maven/       a plain Maven-layout repository: jars, poms and .module files only, no ~/.gradle caches,
#                no lock files, no gc.properties
#   pnpm-store/  the pnpm store from `pnpm fetch`, without .modules.yaml and lock files
# Every file's mtime is 0, so the same inputs give the same bytes. Gradle's scratch home is in the build directory
# ($(CURDIR)), which Gaia drops, so nothing but the two trees is kept.
# Read-only source: Gaia mounts /deps/photonvision read-only (on purpose). Gradle writes its project cache and
# build/reports into the project dir, so it fails with "Could not open file hash cache (/deps/photonvision/.gradle/...)"
# and "Could not create problems-report directory '/deps/photonvision/build/reports/problems'". Gradle therefore runs
# in a copy under the build dir, with its project cache under the build dir too.
# Interim: the make sandbox's PATH is /usr/bin:/bin, and the image's node and pnpm live in /usr/local/bin. Remove this
# line when Gaia's make builder inherits the image config's Env (being built now); Gaia reserves PATH, so it is not
# declared in component.toml.
export PATH := /usr/local/bin:$(PATH)
OUT ?= /work/out
DEPS ?= /deps
PV := $(DEPS)/photonvision
SCRATCH := $(CURDIR)/gradle-scratch

all: $(OUT)/maven $(OUT)/pnpm-store

$(OUT)/maven:
	mkdir -p $(SCRATCH)
	cp -a $(PV) $(CURDIR)/pv && cd $(CURDIR)/pv && GRADLE_USER_HOME=$(SCRATCH) ./gradlew --no-daemon --project-cache-dir $(CURDIR)/project-cache -PArchOverride=linuxarm64 -PstyxBackend=true \
		installArm64Toolchain :photon-targeting:jar :photon-server:shadowJar
	mkdir -p $@
	cd $(SCRATCH)/caches/modules-2/files-2.1 && find . -type f \( -name '*.jar' -o -name '*.pom' -o -name '*.module' \) | sort | \
		while read f; do \
			rel=$${f#./}; group=$$(echo $$rel | cut -d/ -f1); artifact=$$(echo $$rel | cut -d/ -f2); version=$$(echo $$rel | cut -d/ -f3); name=$$(basename $$rel); \
			d=$@/$$(echo $$group | tr . /)/$$artifact/$$version; mkdir -p $$d; cp $$f $$d/$$name; \
		done
	find $@ -exec touch -h -d @0 {} +
	find $@ -name '*.pom' | grep -q .

$(OUT)/pnpm-store:
	cd $(PV) && pnpm fetch --frozen-lockfile --store-dir $@
	find $@ \( -name '.modules.yaml' -o -name '*.lock' -o -name 'pnpm-lock.yaml' \) -delete
	find $@ -exec touch -h -d @0 {} +
