#!/usr/bin/env bash
# Inject the pinned CM5 bootloader EEPROM self-update payload (`pieeprom.upd` + `pieeprom.sig`)
# into partition 1 (LEMNOS-BOOT FAT16) of a raw Raze disk image (`raze-base.disk`) and compress
# it to `.img.xz`.
#
# Why: brand-new factory CM5 modules ship with older SPI EEPROMs (pre-2025-02-11, lacking
# `[boot_count>3]` and RP1/overlay fixes) that cannot boot Lemnos's `config.txt`. Placing
# `pieeprom.upd` + `pieeprom.sig` (no `recovery.bin`) in `p1` root triggers BCM2712's native
# `ENABLE_SELF_UPDATE=1` self-update before `config.txt`/Linux on first power-on via stock
# `rpiboot` + Imager/`dd`. Subsequent boots compare `update-timestamp` (`ts:`) and skip cleanly
# without ever mounting `p1` read-write from Linux (preserving the Lemnos L2 contract).
#
# TODO (upstream declarative path): replace this post-step once `lemnos-ctl boot-partition` and
# Gaia's `slot-boot` recipe accept declarative extra boot-partition files from `boards/raze/`.
set -euo pipefail

if [ "$#" -lt 2 ]; then
  echo "usage: $0 <raw-disk.img> <out.img.xz> [eeprom-dir] [lemnos-ctl] [board-toml] [socs-dir]" >&2
  exit 2
fi

RAW_IN="$1"
OUT_XZ="$2"
SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/../.." && pwd)"
EEPROM_DIR="${3:-$REPO_ROOT/atlas/devices/families/bcm2712/eeprom}"
LEMNOS_CTL="${4:-/mnt/nvme-wd/agy/wt/lemnos/target/debug/lemnos-ctl}"
BOARD_TOML="${5:-$REPO_ROOT/atlas/devices/boards/raze/lemnos-board.toml}"
SOCS_DIR="${6:-/mnt/nvme-wd/agy/wt/lemnos/socs}"

UPD_SRC="$EEPROM_DIR/pieeprom-2025-12-08.upd"
SIG_SRC="$EEPROM_DIR/pieeprom-2025-12-08.sig"
EXPECT_UPD_SHA="aef058c6c223ece5f567ac671ea253943da3227d28536b6b837967f8288beb66"
EXPECT_SIG_SHA="66a716ef29777cf5ace2cb2fbab42bdb4c1416a0a4aef1ef50fcbe06cb62b0f3"

actual_upd_sha="$(sha256sum "$UPD_SRC" | awk '{print $1}')"
actual_sig_sha="$(sha256sum "$SIG_SRC" | awk '{print $1}')"
[ "$actual_upd_sha" = "$EXPECT_UPD_SHA" ] || { echo "pieeprom.upd SHA mismatch: $actual_upd_sha" >&2; exit 1; }
[ "$actual_sig_sha" = "$EXPECT_SIG_SHA" ] || { echo "pieeprom.sig SHA mismatch: $actual_sig_sha" >&2; exit 1; }

WORK="$(mktemp -d "${TMPDIR:-/tmp}/inject-cm5-eeprom.XXXXXX")"
trap 'rm -rf "$WORK"' EXIT

# Verify MBR partition 1 geometry (LBA 2048, 161792 sectors = 79 MiB, type 0x0c)
read -r p1_start p1_size p1_type < <(python3 - "$RAW_IN" <<'PY'
import struct, sys
mbr = open(sys.argv[1], "rb").read(512)
assert mbr[510:512] == b"\x55\xaa", "missing MBR signature"
entry = mbr[446:462]
ptype = entry[4]
lba_start, lba_size = struct.unpack("<II", entry[8:16])
print(f"{lba_start} {lba_size} {ptype:02x}")
PY
)
[ "$p1_start" = "2048" ] && [ "$p1_size" = "161792" ] && [ "$p1_type" = "0c" ] || {
  echo "unexpected p1 geometry: start=$p1_start size=$p1_size type=0x$p1_type" >&2
  exit 1
}

cp "$RAW_IN" "$WORK/disk.img"
dd if="$WORK/disk.img" of="$WORK/p1.fat" bs=512 skip="$p1_start" count="$p1_size" status=none

# Deterministic FAT timestamps (1980-01-01 00:00:00 UTC)
cp "$UPD_SRC" "$WORK/pieeprom.upd"
cp "$SIG_SRC" "$WORK/pieeprom.sig"
touch -u -d "1980-01-01 00:00:00 UTC" "$WORK/pieeprom.upd" "$WORK/pieeprom.sig"

TZ=UTC mcopy -m -i "$WORK/p1.fat" "$WORK/pieeprom.upd" ::/pieeprom.upd
TZ=UTC mcopy -m -i "$WORK/p1.fat" "$WORK/pieeprom.sig" ::/pieeprom.sig

# Read-back SHA-256 verification from inside FAT16 p1
rb_upd_sha="$(mtype -i "$WORK/p1.fat" ::/pieeprom.upd | sha256sum | awk '{print $1}')"
rb_sig_sha="$(mtype -i "$WORK/p1.fat" ::/pieeprom.sig | sha256sum | awk '{print $1}')"
[ "$rb_upd_sha" = "$EXPECT_UPD_SHA" ] || { echo "read-back pieeprom.upd SHA mismatch: $rb_upd_sha" >&2; exit 1; }
[ "$rb_sig_sha" = "$EXPECT_SIG_SHA" ] || { echo "read-back pieeprom.sig SHA mismatch: $rb_sig_sha" >&2; exit 1; }

# Verify Lemnos boot-partition layout integrity (must exit 0, 15/15 ok)
"$LEMNOS_CTL" boot-partition --layout-of "$BOARD_TOML" --socs "$SOCS_DIR" --verify "$WORK/p1.fat"

# Write updated p1 back into raw disk image at LBA 2048
dd if="$WORK/p1.fat" of="$WORK/disk.img" bs=512 seek="$p1_start" count="$p1_size" conv=notrunc status=none

# Verify p2 ext4 is completely clean
read -r p2_start p2_size < <(python3 - "$WORK/disk.img" <<'PY'
import struct, sys
mbr = open(sys.argv[1], "rb").read(512)
entry = mbr[462:478]
lba_start, lba_size = struct.unpack("<II", entry[8:16])
print(f"{lba_start} {lba_size}")
PY
)
dd if="$WORK/disk.img" of="$WORK/p2.ext4" bs=512 skip="$p2_start" count="$p2_size" status=none
/sbin/e2fsck -fn "$WORK/p2.ext4"

raw_bytes="$(stat -c %s "$WORK/disk.img")"
raw_sha="$(sha256sum "$WORK/disk.img" | awk '{print $1}')"

# Compress with xz (matching Gaia gaia.flash.image) and verify
mkdir -p "$(dirname "$OUT_XZ")"
taskset -c 6-31 xz -T13 -6 -c "$WORK/disk.img" > "$OUT_XZ.tmp"
xz -t "$OUT_XZ.tmp"
mv -f "$OUT_XZ.tmp" "$OUT_XZ"

xz_bytes="$(stat -c %s "$OUT_XZ")"
xz_sha="$(sha256sum "$OUT_XZ" | awk '{print $1}')"

echo "OK injected CM5 EEPROM 2025-12-08 (2226a853) into p1:"
echo "  raw: $raw_bytes B  sha256=$raw_sha"
echo "  xz:  $xz_bytes B  sha256=$xz_sha  path=$OUT_XZ"
