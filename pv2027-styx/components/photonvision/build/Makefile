# The PhotonVision 2027 Styx jar, built offline from the prefetch's outputs (../prefetch/Makefile):
#   - Gradle: a fresh, empty GRADLE_USER_HOME. The wrapper distribution and the WPILib toolchain are copied in from the
#     prefetch, and every dependency is read from the exported Maven repository ($(PREFETCH)/maven) through an init
#     script, with --offline. Gradle's own cache is never part of the inputs.
#   - Cargo: a fresh CARGO_HOME whose config (the prefetch's cargo-config.toml) replaces every crate source with the
#     prefetch's vendor/ tree, with --offline --locked and no network.
# -PstyxBackend=true bundles libphotonstyx.so (photon-styx, built by the Gradle task). Output:
# $(OUT)/photonvision-linuxarm64.jar.
#
# Read-only source (see ../prefetch/Makefile): the port's source is copied to $(CURDIR)/pv and built there.
OUT ?= /work/out
DEPS ?= /deps
PV := $(DEPS)/photonvision
PREFETCH := $(DEPS)/prefetch
GRADLE_HOME := $(CURDIR)/gradle-home
CARGO_COPY := $(CURDIR)/cargo-home
export CARGO_HOME := $(CARGO_COPY)
export CARGO_NET_OFFLINE := true
export npm_config_store_dir := $(PREFETCH)/pnpm-store
export npm_config_offline := true

all: $(OUT)/photonvision-linuxarm64.jar

$(CURDIR)/offline-repo.gradle:
	printf '%s\n' \
		'def offlineRepo = uri("file://$(PREFETCH)/maven")' \
		'settingsEvaluated { s -> s.pluginManagement { repositories { maven { url = offlineRepo } } } }' \
		'allprojects { p -> p.repositories { maven { url = offlineRepo } } }' > $@

$(GRADLE_HOME)/.ready: $(CURDIR)/offline-repo.gradle
	mkdir -p $(GRADLE_HOME)/permwrapper/dists $(GRADLE_HOME)/toolchains $(CARGO_COPY)
	cp -a $(PREFETCH)/wrapper/. $(GRADLE_HOME)/permwrapper/dists/
	cp -a $(PREFETCH)/toolchain/. $(GRADLE_HOME)/toolchains/
	chmod -R u+w $(GRADLE_HOME)
	# Cargo reads only the vendored sources: the prefetch's config, with its vendor directory at the prefetch mount.
	sed 's|"vendor"|"$(PREFETCH)/vendor"|' $(PREFETCH)/cargo-config.toml > $(CARGO_COPY)/config.toml
	touch $@

$(OUT)/photonvision-linuxarm64.jar: $(GRADLE_HOME)/.ready
	mkdir -p $(OUT)
	cp -a $(PV) $(CURDIR)/pv
	cd $(CURDIR)/pv && GRADLE_USER_HOME=$(GRADLE_HOME) ./gradlew --offline --no-daemon --project-cache-dir $(CURDIR)/project-cache \
		-I $(CURDIR)/offline-repo.gradle -PArchOverride=linuxarm64 -PstyxBackend=true \
		installArm64Toolchain :photon-targeting:jar :photon-server:shadowJar
	cp $(CURDIR)/pv/photon-server/build/libs/photonvision-*-linuxarm64.jar $@
	test -f $@
	unzip -l $@ | grep -q 'web/docs/index.html' || { echo 'photonvision jar has no web/docs/index.html' >&2; exit 1; }
