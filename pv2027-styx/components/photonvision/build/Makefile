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
export npm_config_frozen_lockfile := true
# pnpm's store index is a SQLite database it writes, so the store is copied into the (writable) build dir.
export PNPM_STORE_DIR := $(CURDIR)/pnpm-store

all: $(OUT)/photonvision-linuxarm64.jar

$(CURDIR)/offline-repo.gradle:
	printf '%s\n' \
		'def offlineRepo = uri("file://$(CURDIR)/maven-repo")' \
		'settingsEvaluated { s -> s.pluginManagement { repositories { maven { url = offlineRepo } } } }' \
		'allprojects { p -> p.repositories { maven { url = offlineRepo } } }' \
		'allprojects { p -> p.afterEvaluate { def n = p.extensions.findByName("node"); if (n != null) { n.download = false } } }' \
		'allprojects { p -> p.afterEvaluate { def ps = p.tasks.findByName("pnpmSetup"); if (ps != null) { ps.enabled = false }; def pi = p.tasks.findByName("pnpmInstall"); if (pi != null) { pi.pnpmCommand = ["pnpm"]; pi.args = ["install", "--frozen-lockfile", "--offline", "--store-dir", System.getenv("PNPM_STORE_DIR")] } } }' > $@
# Node and pnpm come from the build image, pinned by its digest: pnpm 11.28.5, node v24.21.0 (the port pins pnpm 11.0.9,
# which the sandbox cannot download). download=false makes the Node plugin use those; pnpm reads the port's
# pnpm-lock.yaml and the prefetch's store, offline (npm_config_offline, npm_config_store_dir below).

$(GRADLE_HOME)/.ready: $(CURDIR)/offline-repo.gradle
	# The prefetch's maven/ is read-only, and Gradle marks some artifacts executable in place (protoc: "Cannot set … as executable"),
	# so the repository is copied into the build dir and read from there.
	rm -rf $(CURDIR)/maven-repo && mkdir -p $(CURDIR)/maven-repo && cp -a $(PREFETCH)/maven/. $(CURDIR)/maven-repo/ && chmod -R u+w $(CURDIR)/maven-repo
	mkdir -p $(GRADLE_HOME)/permwrapper/dists $(GRADLE_HOME)/toolchains $(CARGO_COPY)
	cp -a $(PREFETCH)/wrapper/. $(GRADLE_HOME)/permwrapper/dists/
	cp -a $(PREFETCH)/toolchain/. $(GRADLE_HOME)/toolchains/
	rm -rf $(CURDIR)/pnpm-store && cp -a $(PREFETCH)/pnpm-store $(CURDIR)/pnpm-store && chmod -R u+w $(CURDIR)/pnpm-store
	chmod -R u+w $(GRADLE_HOME)
	# Cargo reads only the vendored sources: the prefetch's config, with its vendor directory at the prefetch mount.
	sed 's|"vendor"|"$(PREFETCH)/vendor"|' $(PREFETCH)/cargo-config.toml > $(CARGO_COPY)/config.toml
	touch $@

# Cause (probe 7): NativeUtils disables a native binary's tasks when the arm64 toolchain is not found at configuration
# time. The toolchain is installed by the prefetch and copied to $(GRADLE_HOME)/toolchains, where the plugin finds it,
# so this run does not install anything: installArm64Toolchain in the same invocation made configuration see no
# toolchain, the JNI chain was disabled, and shadowJar with it.
# pnpm (in the client build) must not prompt for node_modules removal: CI=true; node_modules is not copied.
export CI := true
$(OUT)/photonvision-linuxarm64.jar: $(GRADLE_HOME)/.ready
	mkdir -p $(OUT)
	mkdir -p $(CURDIR)/pv
	cd $(PV) && tar --exclude=./node_modules --exclude=./photon-server/client/node_modules -cf - . | tar -C $(CURDIR)/pv -xf -
	cd $(CURDIR)/pv && GRADLE_USER_HOME=$(GRADLE_HOME) ./gradlew --offline --no-daemon --project-cache-dir $(CURDIR)/project-cache \
		-I $(CURDIR)/offline-repo.gradle -PArchOverride=linuxarm64 -PstyxBackend=true \
		:photon-targeting:jar :photon-server:shadowJar > $(CURDIR)/gradle-jar.log 2>&1; status=$$?; cat $(CURDIR)/gradle-jar.log; test $$status -eq 0
	# Guard: shadowJar must have executed. A task reported SKIPPED, UP-TO-DATE or FROM-CACHE is not a jar built here.
	grep -q '^> Task :photon-server:shadowJar$$' $(CURDIR)/gradle-jar.log || { echo 'photonvision: :photon-server:shadowJar was not executed (the jar chain was disabled or skipped)' >&2; exit 1; }
	grep -q '^> Task :photon-targeting:jar$$' $(CURDIR)/gradle-jar.log || { echo 'photonvision: :photon-targeting:jar was not executed' >&2; exit 1; }
	cp $(CURDIR)/pv/photon-server/build/libs/photonvision-*-linuxarm64.jar $@
	test -f $@
	unzip -l $@ | grep -q 'web/docs/index.html' || { echo 'photonvision jar has no web/docs/index.html' >&2; exit 1; }
	unzip -l $@ | grep -q 'web/index.html' || { echo 'photonvision jar has no client web/index.html (the built UI)' >&2; exit 1; }
