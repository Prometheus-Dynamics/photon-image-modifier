# The PhotonVision 2027 Styx jar, built offline from the prefetch step's trees (../prefetch/Makefile): the Gradle
# repository is $(DEPS)/prefetch/maven and the pnpm store is $(DEPS)/prefetch/pnpm-store, both read-only.
# -PstyxBackend=true bundles libphotonstyx.so (photon-styx, built by the Gradle task), with Eidos through EIDOS_PATH
# (the dev line's raze/scripts/build-photonvision-jar.sh).
# Output: $(OUT)/photonvision-linuxarm64.jar.
# Read-only source (see ../prefetch/Makefile): Gradle runs in a copy under the build dir, with its project cache
# there too, for the errors "Could not open file hash cache (/deps/photonvision/.gradle/...)" and "Could not create
# problems-report directory '/deps/photonvision/build/reports/problems'".
# Interim: the make sandbox's PATH is /usr/bin:/bin, and the image's node and pnpm live in /usr/local/bin. Remove this
# line when Gaia's make builder inherits the image config's Env (being built now); Gaia reserves PATH, so it is not
# declared in component.toml.
export PATH := /usr/local/bin:$(PATH)
OUT ?= /work/out
DEPS ?= /deps
PV := $(DEPS)/photonvision
PREFETCH := $(DEPS)/prefetch
export EIDOS_PATH := $(DEPS)/eidos
export npm_config_store_dir := $(PREFETCH)/pnpm-store
export npm_config_offline := true

all: $(OUT)/photonvision-linuxarm64.jar

$(OUT)/photonvision-linuxarm64.jar:
	mkdir -p $(OUT)
	cp -a $(PV) $(CURDIR)/pv && cd $(CURDIR)/pv && GRADLE_USER_HOME=$(CURDIR)/gradle-home ./gradlew --offline --no-daemon --project-cache-dir $(CURDIR)/project-cache -PArchOverride=linuxarm64 -PstyxBackend=true \
		-PmavenOfflineRepo=$(PREFETCH)/maven installArm64Toolchain :photon-targeting:jar :photon-server:shadowJar
	cp $(CURDIR)/pv/photon-server/build/libs/photonvision-*-linuxarm64.jar $@
	unzip -l $@ | grep -q 'web/docs/index.html' || { echo 'photonvision jar has no web/docs/index.html' >&2; exit 1; }
