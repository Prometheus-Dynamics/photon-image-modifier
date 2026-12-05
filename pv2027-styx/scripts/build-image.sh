#!/usr/bin/env bash
# Build the PhotonVision 2027 image from this recipe: check the lock, then `gaia build`.
#
#   scripts/build-image.sh <image-number> [--print]
#
# <image-number> is the image's running number (1514 for beta.1514). With --print the script shows the image
# metadata and the two gaia commands and runs nothing.
#
# What it works out from the checkout:
#   base      the HeliOS commit of the `atlas/` submodule (8 hex digits): the base OS the product extends
#   version   <series>.<image-number>-raze+<base>                           -> --setting raze-base.version
#   slot      photonvision-pv2027-styx-<series>.<image-number>-raze-<base>  -> --setting raze-base.slot
#   metadata  image-metadata-<image-number>.json (PhotonVision's General page, "Image Version"): the version,
#             this recipe's commit, the product and the repo                -> --input image-metadata
#
# The recipe must be committed and clean, with `atlas/` checked out at the commit the recipe records, so the image
# names the commit it was built from.
#
# Environment:
#   GAIA                     the gaia binary. Default: the Gaia commit HeliOS pins in atlas/devices/gaia.lock, where
#                            Atlas keeps it: ~/.cache/atlas/gaia/<commit>/bin/gaia
#   GAIA_RECIPES             that Gaia's recipes. Default: <the same directory>/src/recipes
#   GAIA_STORE, TMPDIR       read by gaia itself (the content store; scratch space)
#   GAIA_JOBS                --jobs (default 16)
#   PV_IMAGE_SERIES          the version before the image number (default 2027.0.0-beta)
#   PV_GIT_MIRRORS           a directory holding photonvision.git and eidos.git, clones on this machine that gaia
#                            asks before the remote (--git-local); optional
#   PV_BUILD_OUT             where the metadata file is written (default: output/ at the top of this repo)
#   ATLAS_BENCH_SEED_FILE    the signing key's seed file and its public key; both required for a build
#   ATLAS_BENCH_PUBKEY_FILE
#
# The product is named `./product.toml`, not `product.toml`: with a bare file name this Gaia writes the checkout's
# absolute path into the lock's raze-base.os.downloads digest, and the lock then matches in that one directory only.
#
# beta.1514, as built on 2026-12-04 and staged as photonvision-pv2027-styx-beta.1514-9ca12470.flash:
#   scripts/build-image.sh 1514      with Gaia 2c9ff1c8 and HeliOS 9ca12470 in atlas/ (the same gaia build command,
#                                    the product named `product.toml`)
#   raze-base.flash  sha256 eb9ec570812b8b9c78880a1157492f6b351b2b0f77b28b5ff49d279605c74c82
set -euo pipefail

usage() {
  echo "usage: $0 <image-number> [--print]" >&2
  exit 2
}

number=""
print_only=0
for arg in "$@"; do
  case "$arg" in
    --print) print_only=1 ;;
    -h | --help) usage ;;
    *[!0-9]* | "") usage ;;
    *) [ -z "$number" ] || usage; number="$arg" ;;
  esac
done
[ -n "$number" ] || usage

script_dir="$(cd "$(dirname "$0")" && pwd)"
product_dir="$(cd "$script_dir/.." && pwd)"
repo_root="$(cd "$product_dir/.." && pwd)"
base_dir="$repo_root/atlas"

[ -f "$base_dir/devices/gaia.lock" ] || {
  echo "the base OS is not checked out: run \`git submodule update --init atlas\` in $repo_root" >&2
  exit 1
}

series="${PV_IMAGE_SERIES:-2027.0.0-beta}"
base="$(git -C "$base_dir" rev-parse --short=8 HEAD)"
recipe_commit="$(git -C "$repo_root" rev-parse HEAD)"
version="$series.$number-raze+$base"
slot="photonvision-pv2027-styx-$series.$number-raze-$base"

gaia_commit="$(sed -n 's/^commit = "\([0-9a-f]\{40\}\)"$/\1/p' "$base_dir/devices/gaia.lock")"
[ -n "$gaia_commit" ] || { echo "no Gaia commit in $base_dir/devices/gaia.lock" >&2; exit 1; }
gaia="${GAIA:-$HOME/.cache/atlas/gaia/$gaia_commit/bin/gaia}"
recipes="${GAIA_RECIPES:-$(dirname "$(dirname "$gaia")")/src/recipes}"
python="$(command -v python3)"

out_dir="${PV_BUILD_OUT:-$repo_root/output}"
metadata="$out_dir/image-metadata-$number.json"
metadata_json="$(
  cat <<EOF
{
  "build_date": "$(date -Is)",
  "commit_sha": "$recipe_commit",
  "commit_tag": "$version",
  "image_name": "photonvision-pv2027-styx",
  "image_source": "https://github.com/Prometheus-Dynamics/photon-image-modifier"
}
EOF
)"

git_local=()
if [ -n "${PV_GIT_MIRRORS:-}" ]; then
  git_local=(
    --git-local "https://github.com/Prometheus-Dynamics/photonvision.git=$PV_GIT_MIRRORS/photonvision.git"
    --git-local "https://github.com/Prometheus-Dynamics/Eidos.git=$PV_GIT_MIRRORS/eidos.git"
  )
fi

lock_cmd=("$gaia" lock ./product.toml --check "${git_local[@]}")
build_cmd=(
  "$gaia" build ./product.toml --jobs "${GAIA_JOBS:-16}"
  --setting "raze-base.version=$version"
  --setting "raze-base.slot=$slot"
  --input "image-metadata=$metadata"
  --recipes "$recipes"
  --tool "python=$python"
  "${git_local[@]}"
)

if [ "$print_only" -eq 1 ]; then
  echo "# in $product_dir"
  echo "# $metadata:"
  echo "$metadata_json"
  printf '%q ' "${lock_cmd[@]}"; echo
  printf '%q ' "${build_cmd[@]}"; echo
  exit 0
fi

[ -z "$(git -C "$repo_root" status --porcelain)" ] || {
  echo "the recipe has uncommitted changes (or atlas/ is not at the commit the recipe records): commit first" >&2
  exit 1
}
[ -x "$gaia" ] || { echo "no gaia at $gaia: set GAIA (and GAIA_RECIPES)" >&2; exit 1; }
[ -d "$recipes" ] || { echo "no recipes at $recipes: set GAIA_RECIPES" >&2; exit 1; }
: "${ATLAS_BENCH_SEED_FILE:?set it to the signing key seed file}"
: "${ATLAS_BENCH_PUBKEY_FILE:?set it to the signing public key}"

mkdir -p "$out_dir"
echo "$metadata_json" > "$metadata"

cd "$product_dir"
echo "== $version: recipe $recipe_commit, base $base, gaia $gaia_commit"
"${lock_cmd[@]}"
"${build_cmd[@]}"
