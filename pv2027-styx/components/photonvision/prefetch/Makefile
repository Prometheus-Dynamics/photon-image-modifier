# The PhotonVision 2027 dependency prefetch, run once with network by Gaia (builder make, network = true, locked as a
# fixed digest). Its $(OUT) is mounted read-only at /deps/prefetch in the jar build (../build/Makefile).
#
# Output (under $(OUT)), each a stable tree; Gradle's own cache is not kept (it holds timestamps and lock files):
#   maven/      every artifact Gradle resolved (jars, natives, poms, .module files, plugin markers), in a plain file
#               repository: group/artifact/version/filename. The offline jar build reads it through an init script.
#   wrapper/    the Gradle distribution the wrapper unpacked (permwrapper/dists), verified below against
#               GRADLE_DIST_SHA256 (the sha256 services.gradle.org publishes)
#   toolchain/  the WPILib arm64 toolchain that installArm64Toolchain installs (toolchains/)
#   vendor/     `cargo vendor --locked` for photon-styx: every crate Cargo.lock names (registry and git), and
#   cargo-config.toml  the source-replacement config vendor printed for it
#   pnpm-store/ the pnpm content store (v11/files) and its index (v11/index.db, written canonically), filled from
#               photon-client's lockfile by the image's pnpm 11.28.5 and checked by an offline frozen install
# Every file's mtime is 0, so the same inputs give the same bytes.
#
# Read-only source: Gaia mounts /deps/photonvision read-only, so every tool that writes into the project is run in a
# copy under the build dir. Gradle's project cache and build/reports are written there (errors: "Could not open file hash
# cache (/deps/photonvision/.gradle/...)", "Could not create problems-report directory '/deps/photonvision/build/reports/...'").
# pnpm writes a temporary lockfile into the project ("[EROFS] EROFS: read-only file system, open
# '/deps/photonvision/.pnpm-lock.yaml.*.tmp'"), so it fetches from a copy too.
# Gaia can supply read-only source trees. Restore owner write access only on the scratch copies.
# Source copies exclude node_modules and .gradle: per-machine state, not inputs.
OUT ?= /work/out
DEPS ?= /deps
PV := $(DEPS)/photonvision
# pnpm 11.0.9 (the pinned download source "pnpm"): the version that wrote the port's lockfile.
PNPM := node $(DEPS)/pnpm/dist/pnpm.mjs
GRADLE_HOME := $(CURDIR)/gradle-home
GRADLE_DIST_SHA256 := 2ab2958f2a1e51120c326cad6f385153bb11ee93b3c216c5fccebfdfbb7ec6cb
# The git revs the port's Cargo.lock records (checked by the cargo rule); they match the component's [sources].
EIDOS_REV := 6cf06839a9814ad2dd126d564816c83c66c518e7
STYX_REV := 035996da5803793174862cfb958727c8f07e9e8c
LEMNOS_REV := 71efcfbe5d10c758637cf7bc299c05830d40e28f

all: $(OUT)/maven $(OUT)/wrapper $(OUT)/toolchain $(OUT)/vendor $(OUT)/pnpm-store $(OUT)/docs-html

# The jar bundles the offline docs (the port's build.gradle bundles docs/build/html when it exists): built here, with network,
# from the port's pinned docs/requirements.txt (exact versions) into a venv, then exported. The build copies it into place.
$(OUT)/docs-html:
	venv=$$(mktemp -d $(CURDIR)/sphinx-venv.XXXX) && python3 -m venv $$venv && $$venv/bin/pip install --quiet --disable-pip-version-check -r $(PV)/docs/requirements.txt && \
	src=$$(mktemp -d $(CURDIR)/docs-src.XXXX) && cp -a $(PV)/docs/. $$src/ && chmod -R u+w $$src && cd $$src && make html SPHINXBUILD=$$venv/bin/sphinx-build SPHINXOPTS="--keep-going -q" && \
	mkdir -p $@ && cp -a $$src/build/html/. $@/ && rm -rf $@/.doctrees $@/.buildinfo $@/_sources
# .buildinfo carries Sphinx's config hash, which varies between runs of the same inputs (it differed in a
# rebuild: b1855386 vs fc13080b, the only differing file); .doctrees and _sources are not served. Only the HTML ships.
	test -f $@/index.html || { echo 'prefetch: the docs build produced no index.html' >&2; exit 1; }
	find $@ -exec touch -h -d @0 {} +

# One Gradle run with network, into a scratch Gradle home. The init script resolves every configuration (including
# the native wpilib artifacts that the JNI link tasks read, which the jar's own tasks do not always reach).
$(GRADLE_HOME)/.ran:
	mkdir -p $(GRADLE_HOME)
	# The wrapper does not keep the distribution zip after it unpacks, so the zip is fetched here and checked
	# against the pinned sha256 (the one services.gradle.org publishes). The wrapper's own copy is not checked.
	curl -sSfL -o $(CURDIR)/gradle-9.4.1-bin.zip https://services.gradle.org/distributions/gradle-9.4.1-bin.zip
	test "$$(sha256sum $(CURDIR)/gradle-9.4.1-bin.zip | cut -d' ' -f1)" = "$(GRADLE_DIST_SHA256)"
	mkdir -p $(CURDIR)/pv && tar --mode=u+w --exclude=node_modules --exclude=.gradle -C $(PV) -cf - . | tar -C $(CURDIR)/pv -xf -
	# 1. Install the WPILib toolchain (a real run: it is needed on disk).
	cd $(CURDIR)/pv && GRADLE_USER_HOME=$(GRADLE_HOME) ./gradlew --no-daemon --project-cache-dir $(CURDIR)/project-cache \
		-I $(SRC)/resolve-all.gradle -PArchOverride=linuxarm64 -PstyxBackend=true installArm64Toolchain
	# 2. Drive the jar step's own task graph in dry run (-m): nothing compiles, but the task graph is built, and
	#    resolve-all.gradle resolves every configuration of it at taskGraph.whenReady (uberheaders included, which
	#    the JNI compile reads for cscore-cpp's headers zip).
	cd $(CURDIR)/pv && GRADLE_USER_HOME=$(GRADLE_HOME) ./gradlew --no-daemon -m --project-cache-dir $(CURDIR)/project-cache \
		-I $(SRC)/resolve-all.gradle -PArchOverride=linuxarm64 -PstyxBackend=true \
		installArm64Toolchain :photon-targeting:jar :photon-server:shadowJar
	touch $@

$(OUT)/maven: $(GRADLE_HOME)/.ran
	mkdir -p $@
	cd $(GRADLE_HOME)/caches/modules-2/files-2.1 && find . -type f | sort | \
		while read f; do \
			rel=$${f#./}; group=$$(echo $$rel | cut -d/ -f1); artifact=$$(echo $$rel | cut -d/ -f2); version=$$(echo $$rel | cut -d/ -f3); name=$$(basename $$rel); \
			d=$@/$$(echo $$group | tr . /)/$$artifact/$$version; mkdir -p $$d; cp $$f $$d/$$name; \
		done
	find $@ -exec touch -h -d @0 {} +
	find $@ -name '*.pom' | grep -q .
	# Guard: the jar's JNI compile reads cscore-cpp's headers zip offline. A missing one fails here, not at the jar step.
	test -f $@/org/wpilib/cscore/cscore-cpp/2027.0.0-alpha-7/cscore-cpp-2027.0.0-alpha-7-headers.zip || { echo 'prefetch: cscore-cpp-2027.0.0-alpha-7-headers.zip is missing from maven/' >&2; exit 1; }

$(OUT)/wrapper: $(GRADLE_HOME)/.ran
	mkdir -p $@
	cp -a $(GRADLE_HOME)/permwrapper/dists/. $@/
	find $@ -exec touch -h -d @0 {} +

$(OUT)/toolchain: $(GRADLE_HOME)/.ran
	mkdir -p $@
	cp -a $(GRADLE_HOME)/toolchains/. $@/
	find $@ -exec touch -h -d @0 {} +

$(OUT)/vendor:
	mkdir -p $(OUT) $(CURDIR)/cargo-scratch
	# Cargo gets no network in the jar build. `cargo vendor --locked` writes every crate Cargo.lock names (registry
	# crates and the git sources) into vendor/, and prints the source-replacement config for it. Vendor depends only on
	# Cargo.lock, not on the registry's state, so it is the same tree every run. The git sources are fetched through
	# insteadOf (GIT_CONFIG_*) from the sources Gaia fetched, with no credentials.
	# The port's Cargo.lock must name exactly these revs, or the objects would not be the ones it records.
	grep -q 'Eidos.git?rev=$(EIDOS_REV)#' $(PV)/photon-styx/Cargo.lock
	grep -q 'Styx.git?rev=$(STYX_REV)#' $(PV)/photon-styx/Cargo.lock
	grep -q 'Lemnos.git?rev=$(LEMNOS_REV)#' $(PV)/photon-styx/Cargo.lock
	# Vendor runs in a writable copy, so a lock that would have to change fails here (the diff below shows it); the
	# port's Cargo.lock is not written.
	mkdir -p $(CURDIR)/pvc && tar --mode=u+w --exclude=node_modules --exclude=.gradle -C $(PV) -cf - . | tar -C $(CURDIR)/pvc -xf -
	cd $(CURDIR)/pvc && CARGO_HOME=$(CURDIR)/cargo-scratch CARGO_NET_GIT_FETCH_WITH_CLI=true CARGO_NET_RETRY=0 \
		GIT_CONFIG_COUNT=3 \
		GIT_CONFIG_KEY_0=url.file://$(DEPS)/eidos.git.insteadOf GIT_CONFIG_VALUE_0=https://github.com/Prometheus-Dynamics/Eidos.git \
		GIT_CONFIG_KEY_1=url.file://$(DEPS)/styx.git.insteadOf GIT_CONFIG_VALUE_1=https://github.com/Prometheus-Dynamics/Styx.git \
		GIT_CONFIG_KEY_2=url.file://$(DEPS)/lemnos.git.insteadOf GIT_CONFIG_VALUE_2=https://github.com/Prometheus-Dynamics/Lemnos.git \
		cargo vendor --locked --manifest-path photon-styx/Cargo.toml vendor > $(OUT)/cargo-config.toml
	diff $(PV)/photon-styx/Cargo.lock $(CURDIR)/pvc/photon-styx/Cargo.lock
	mkdir -p $(OUT)
	mv $(CURDIR)/pvc/vendor $(OUT)/vendor
	# The vendor tree is kept as written; mtimes are fixed so the same inputs give the same bytes.
	find $(OUT)/vendor -exec touch -h -d @0 {} +
	touch -h -d @0 $(OUT)/cargo-config.toml

# The pnpm store is filled from photon-client's own lockfile (pnpm-lock.yaml, pnpm-workspace.yaml) in a clean dir, with
# the image's pnpm (11.28.5), not from the port root (which has no lockfile). Only the content (v11/files) and the index
# are kept; the index is rewritten canonically (dump and reload), since the raw SQLite file carries a change counter.
# Two guards: the store is non-empty, and an offline frozen install from a copy of it succeeds in a scratch copy.
$(OUT)/pnpm-store:
	clean=$$(mktemp -d $(CURDIR)/pnpm-clean.XXXX) && raw=$$(mktemp -d $(CURDIR)/pnpm-raw.XXXX) && \
	cp $(PV)/photon-client/package.json $(PV)/photon-client/pnpm-lock.yaml $(PV)/photon-client/pnpm-workspace.yaml $$clean/ && \
	cd $$clean && $(PNPM) install --frozen-lockfile --store-dir $$raw && cd $(CURDIR) && \
	mkdir -p $@/v11 && cp -a $$raw/v11/files $@/v11/files && \
	python3 -I $(SRC)/canon-index.py $$raw/v11/index.db $@/v11/index.db
	test "$$(find $@/v11/files -type f | wc -l)" -gt 1000 || { echo 'photonvision prefetch: the pnpm store is empty or too small' >&2; exit 1; }
	probe=$$(mktemp -d $(CURDIR)/pnpm-probe.XXXX) && check=$$(mktemp -d $(CURDIR)/pnpm-check.XXXX) && fresh=$$(mktemp -d $(CURDIR)/pnpm-home.XXXX) && cp -a $@ $$probe/store && \
	cp $(PV)/photon-client/package.json $(PV)/photon-client/pnpm-lock.yaml $(PV)/photon-client/pnpm-workspace.yaml $$check/ && \
	cd $$check && env HOME=$$fresh XDG_CACHE_HOME=$$fresh/.cache $(PNPM) install --frozen-lockfile --offline --store-dir $$probe/store || { echo 'photonvision prefetch: the store is missing a package the lockfile needs (offline install failed)' >&2; exit 1; }
	find $@ -exec touch -h -d @0 {} +
