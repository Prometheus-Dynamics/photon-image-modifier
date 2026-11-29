# The PhotonVision JRE: jlink from the pinned Temurin 25.0.4.1+1 jmods ($(DEPS)/jmods) with the pinned host JDK
# ($(DEPS)/host-jdk, an x86_64 Temurin JDK), then the dev line's removals and the target strip, into $(OUT)/jre.
# The steps and the module list are raze/assets/buildroot/external/package/photonvision-jre/photonvision-jre.mk.
OUT ?= /work/out
DEPS ?= /deps
JMODS := $(dir $(firstword $(shell find $(DEPS)/jmods -name java.base.jmod)))
MODULES := java.base,java.desktop,java.instrument,java.logging,java.management,java.naming,java.security.jgss,java.sql,jdk.unsupported,jdk.zipfs,jdk.management,jdk.net,jdk.httpserver,jdk.crypto.ec

all: $(OUT)/jre

$(OUT)/jre:
	rm -rf $@
	$(DEPS)/host-jdk/bin/jlink -J-Djava.io.tmpdir=$(TMPDIR) --module-path $(JMODS) --add-modules $(MODULES) \
		--strip-java-debug-attributes --no-header-files --no-man-pages --compress=zip-0 --output $@
	cd $@ && rm -f lib/libawt_xawt.so lib/libjawt.so lib/libsplashscreen.so lib/libjsound.so bin/keytool
	cd $@ && find . -type f \( -name '*.so' -o -path './bin/*' -o -name jspawnhelper -o -name jexec \) \
		-exec aarch64-linux-gnu-strip --strip-unneeded {} +
	test -f $@/bin/java
	test -f $@/lib/modules
