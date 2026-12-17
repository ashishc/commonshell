#!/bin/sh
# Verifies NSIS_HOOK_PREUNINSTALL in hooks.nsh: an update reinstall ($UpdateMode
# = 1) must keep $INSTDIR\bin\cs.exe, and a real uninstall ($UpdateMode = 0)
# must still remove it. Needs makensis (NSIS) on PATH or at $MAKENSIS.
#
# Regression test for: an update deleted bin\cs.exe via Delete /REBOOTOK
# unconditionally, which (when the file was open, as it usually is) queued
# the delete for next reboot and could then delete the *new* install's copy
# instead, breaking `cs` on Windows until a reboot.
set -eu

ROOT=$(cd "$(dirname "$0")" && pwd)
MAKENSIS=${MAKENSIS:-makensis}
command -v "$MAKENSIS" >/dev/null 2>&1 || { echo "makensis not found (set MAKENSIS or put it on PATH)" >&2; exit 1; }
# makensis is a native Windows exe: paths embedded in the generated .nsi need
# to be Windows-style, not the POSIX paths this script otherwise works with.
winpath() { command -v cygpath >/dev/null 2>&1 && cygpath -w "$1" || printf '%s' "$1"; }
ROOT_WIN=$(winpath "$ROOT")

WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT
WORK_WIN=$(winpath "$WORK")

run_case() {
  MODE=$1 # 1 = update reinstall, 0 = real uninstall
  INST="$WORK/inst_$MODE"
  mkdir -p "$INST/bin"
  : > "$INST/bin/cs.exe"
  cat > "$WORK/case_$MODE.nsi" <<EOF
!include "LogicLib.nsh"
!include "$ROOT_WIN\\hooks.nsh"
RequestExecutionLevel user
SilentInstall silent
Var UpdateMode
OutFile "$WORK_WIN\\case_$MODE.exe"
InstallDir "$(winpath "$INST")"
Section
  StrCpy \$UpdateMode "$MODE"
  !insertmacro NSIS_HOOK_PREUNINSTALL
SectionEnd
EOF
  "$MAKENSIS" -V2 "$(winpath "$WORK/case_$MODE.nsi")" > "$WORK/case_$MODE.log" 2>&1 \
    || { cat "$WORK/case_$MODE.log" >&2; echo "makensis failed to compile the mode=$MODE case" >&2; exit 1; }
  chmod +x "$WORK/case_$MODE.exe"
  cmd //c "$(winpath "$WORK/case_$MODE.exe")" /S
}

run_case 1
if [ ! -f "$WORK/inst_1/bin/cs.exe" ]; then
  echo "FAIL: an update (UpdateMode=1) removed bin\\cs.exe - it must be kept" >&2
  exit 1
fi
echo "ok: an update keeps bin\\cs.exe"

run_case 0
if [ -f "$WORK/inst_0/bin/cs.exe" ]; then
  echo "FAIL: a real uninstall (UpdateMode=0) left bin\\cs.exe behind" >&2
  exit 1
fi
echo "ok: a real uninstall still removes bin\\cs.exe"

echo "PASS"
