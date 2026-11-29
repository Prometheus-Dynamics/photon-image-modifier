# The PhotonVision 2027 Styx jar, built offline from the prefetch step's trees (../prefetch/Makefile): the Gradle
# repository is $(DEPS)/prefetch/maven and the pnpm store is $(DEPS)/prefetch/pnpm-store, both read-only.
# -PstyxBackend=true bundles libphotonstyx.so (photon-styx, built by the Gradle task), with Eidos through EIDOS_PATH
# (the dev line's raze/scripts/build-photonvision-jar.sh).
# Output: $(OUT)/photonvision-linuxarm64.jar.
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
	cd $(PV) && GRADLE_USER_HOME=$(CURDIR)/gradle-home ./gradlew --offline --no-daemon -PArchOverride=linuxarm64 -PstyxBackend=true \
		-PmavenOfflineRepo=$(PREFETCH)/maven installArm64Toolchain :photon-targeting:jar :photon-server:shadowJar
	cp $(PV)/photon-server/build/libs/photonvision-*-linuxarm64.jar $@
	test -f $@
	unzip -l $@ | grep -q 'web/docs/index.html' || { echo 'photonvision jar has no web/docs/index.html' >&2; exit 1; }
