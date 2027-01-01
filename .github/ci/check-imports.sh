#!/usr/bin/env bash
# usage: check-imports.sh ARCHIVE. A shipped program may only need DLLs that Windows itself has.
set -euo pipefail

[ $# -eq 1 ] || { echo "usage: check-imports.sh ARCHIVE" >&2; exit 2; }
unpacked=$(mktemp -d)
trap 'rm -rf -- "$unpacked"' EXIT
tar -xzf "$1" -C "$unpacked"
foreign=0
for program in $(find "$unpacked" -type f \( -iname '*.exe' -o -iname '*.dll' \)); do
  imports=$(objdump -p "$program" | sed -n 's/.*DLL Name: //p')
  [ -n "$imports" ] || { echo "::error::no import table read in ${program##*/}"; exit 1; }
  for dll in $imports; do
    case "${dll,,}" in
      api-ms-win-*|ext-ms-win-*) ;;
      advapi32.dll|bcrypt.dll|bcryptprimitives.dll|combase.dll|comctl32.dll|crypt32.dll|d2d1.dll|d3d11.dll|d3dcompiler_47.dll) ;;
      dwmapi.dll|dwrite.dll|dxgi.dll|gdi32.dll|imm32.dll|iphlpapi.dll|kernel32.dll|msimg32.dll|ntdll.dll|ole32.dll|oleaut32.dll) ;;
      propsys.dll|shell32.dll|shlwapi.dll|user32.dll|userenv.dll|usp10.dll|winmm.dll|ws2_32.dll) ;;
      *) echo "::error::${program##*/} imports $dll, which is not part of Windows"; foreign=1 ;;
    esac
  done
done
[ "$foreign" = 0 ]
