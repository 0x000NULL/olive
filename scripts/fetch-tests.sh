#!/bin/sh
# Fetch Game Boy test ROMs into $OLIVE_TESTS_DIR (default tools/tests). The CI twin of
# fetch-tests.ps1: keep the pinned versions in step.
set -eu
dir="${OLIVE_TESTS_DIR:-$(dirname "$0")/../tools/tests}"
mkdir -p "$dir"
cd "$dir"

MOONEYE=mts-20260714-0944-31510e1
DMG_ACID2=v1.0
CGB_ACID2=v1.1
RTC3TEST=v004
RGBDS=v1.0.4

clone() { [ -d "$2/.git" ] || git clone -q --depth 1 "$1" "$2"; }

clone https://github.com/retrio/gb-test-roms.git gb-test-roms
clone https://github.com/LIJI32/SameSuite.git samesuite
clone https://github.com/robert/gameboy-doctor.git gameboy-doctor

if [ ! -d mooneye/acceptance ]; then
  curl -sSfL "https://gekkio.fi/files/mooneye-test-suite/$MOONEYE/$MOONEYE.tar.gz" | tar -xz
  mv "$MOONEYE" mooneye
fi

mkdir -p acid2
[ -f acid2/dmg-acid2.gb ] || curl -sSfL -o acid2/dmg-acid2.gb "https://github.com/mattcurrie/dmg-acid2/releases/download/$DMG_ACID2/dmg-acid2.gb"
[ -f acid2/cgb-acid2.gbc ] || curl -sSfL -o acid2/cgb-acid2.gbc "https://github.com/mattcurrie/cgb-acid2/releases/download/$CGB_ACID2/cgb-acid2.gbc"
clone https://github.com/mattcurrie/dmg-acid2.git acid2/dmg-src
clone https://github.com/mattcurrie/cgb-acid2.git acid2/cgb-src
mkdir -p rtc3test
[ -f rtc3test/rtc3test.gb ] || curl -sSfL -o rtc3test/rtc3test.gb "https://github.com/aaaaaa123456789/rtc3test/releases/download/$RTC3TEST/rtc3test.gb"
# SameSuite ships as sources: build it with rgbds (downloaded beside the tests).
if [ ! -f samesuite/dma/hdma_mode0.gb ]; then
  mkdir -p rgbds
  [ -x rgbds/rgbasm ] || curl -sSfL "https://github.com/gbdev/rgbds/releases/download/$RGBDS/rgbds-linux-x86_64.tar.xz" | tar -xJ -C rgbds
  R="$(pwd)/rgbds"
  (cd samesuite && find . -name '*.asm' | while read -r a; do
    b="${a%.asm}"
    "$R/rgbasm" -I include/ -o "$b.o" "$a" && "$R/rgblink" -o "$b.gb" -n "$b.sym" "$b.o" && "$R/rgbfix" -jv "$b.gb"
  done)
fi
echo "done: OLIVE_TESTS_DIR=$(pwd)"
