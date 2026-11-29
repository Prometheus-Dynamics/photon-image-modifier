#!/bin/sh
# Builds the PhotonVision JRE with jlink from Temurin 25.0.4.1+1 prebuilt jmods (the dev line's
# raze/assets/buildroot/external/package/photonvision-jre/photonvision-jre.mk, the same steps and modules).
#   $1 = the host JDK tree input (the x86_64 Temurin JDK archive, extracted here)
#   $2 = the aarch64 jmods input (the Temurin jmods archive)
#   $3 = the output directory; the jlink image goes to $3/image
set -eu
HOST_JDK_ARCHIVE="$1"/OpenJDK25U-jdk_x64_linux_hotspot_25.0.4.1_1.tar.gz
JMODS_ARCHIVE="$2"/OpenJDK25U-jmods_aarch64_linux_hotspot_25.0.4.1_1.tar.gz
OUT="$3"
WORK="$OUT/work"
rm -rf "$WORK" "$OUT/image"
mkdir -p "$WORK/host-jdk" "$WORK/jmods" "$WORK/tmp"
tar -xzf "$HOST_JDK_ARCHIVE" -C "$WORK/host-jdk" --strip-components=1
tar -xzf "$JMODS_ARCHIVE" -C "$WORK/jmods" --strip-components=1
# jlink's module path is the aarch64 jmods; the host JDK runs it.
"$WORK/host-jdk/bin/jlink" -J-Djava.io.tmpdir="$WORK/tmp" \
    --module-path "$WORK/jmods" \
    --add-modules java.base,java.desktop,java.instrument,java.logging,java.management,java.naming,java.security.jgss,java.sql,jdk.unsupported,jdk.zipfs,jdk.management,jdk.net,jdk.httpserver,jdk.crypto.ec \
    --strip-java-debug-attributes --no-header-files --no-man-pages \
    --compress=zip-0 \
    --output "$OUT/image"
cd "$OUT/image"
rm -f lib/libawt_xawt.so lib/libjawt.so lib/libsplashscreen.so lib/libjsound.so bin/keytool
# The target natives are stripped with the target toolchain (binutils-aarch64-linux-gnu in the build image); the
# host strip cannot read aarch64 objects. Every shared object and every file in bin/ is stripped.
find . -type f \( -name '*.so' -o -path './bin/*' -o -name jspawnhelper -o -name jexec \) -exec aarch64-linux-gnu-strip --strip-unneeded {} +
rm -rf "$WORK"
