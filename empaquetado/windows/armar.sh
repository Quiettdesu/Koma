#!/bin/sh
# Arma el instalador de Windows. Uso, desde la raíz del repositorio:
#   sh empaquetado/windows/armar.sh <carpeta> <salida.exe> [opciones de makensis]
# La carpeta trae koma.exe, LICENSE.txt y LICENCIAS.txt.
set -eu

files=$(cd "$1" && pwd)
out=$(cd "$(dirname "$2")" && pwd)/$(basename "$2")
shift 2
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
cd empaquetado/windows
makensis -V2 -WX -INPUTCHARSET UTF8 -DVERSION="$version" -DARCHIVOS="$files" -DSALIDA="$out" "$@" koma.nsi
