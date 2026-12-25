#!/usr/bin/env bash
# Rebuilds the two Inter Variable subsets in src/fonts/ that the SPA ships next to app.css.
#
#   scripts/subset-inter.sh <InterVariable.woff2>
#
# The source is the upright variable font of the `inter-ui` package (4.1.1:
# package/variable/InterVariable.woff2, sha256 693b77d4…a8e3). It needs fontTools and brotli
# (`pip install fonttools brotli`).
#
# Off-the-shelf subsets (Fontsource, Google Fonts) drop the stylistic sets, so `cv11` (the
# single-storey a) and `ss01` (open digits) that app.css turns on would do nothing. These keep them,
# with tabular figures, kerning and the marks, and leave out every other alternate to stay small.
# Latin carries the arrows and keys the shell prints (↑ ↓ ↵ ⌘ ✓); Cyrillic is the Russian alphabet.
set -euo pipefail
source=${1:?usage: scripts/subset-inter.sh <InterVariable.woff2>}
out=$(cd "$(dirname "$0")/.." && pwd)/src/fonts
features=kern,liga,calt,ccmp,locl,mark,mkmk,rlig,tnum,pnum,lnum,case,cv11,ss01,zero,frac,numr,dnom
latin=U+0000-00FF,U+0131,U+0152-0153,U+02BB-02BC,U+02C6,U+02DA,U+02DC,U+0304,U+0308,U+0329,U+2000-206F,U+20AC,U+2122,U+2190-2199,U+21B5,U+2212,U+2215,U+2318,U+2713,U+FEFF,U+FFFD
cyrillic=U+0301,U+0400-045F,U+0490-0491,U+04B0-04B1,U+2116
for subset in latin cyrillic; do
  python3 -m fontTools.subset "$source" --unicodes="${!subset}" --layout-features="$features" \
    --flavor=woff2 --output-file="$out/inter-$subset.woff2"
done
ls -l "$out"/inter-*.woff2
