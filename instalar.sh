#!/bin/sh
# Instala o actualiza Koma en Linux, sin compilar y sin permisos de administrador:
#   (curl -fsSL URL || wget -qO- URL) | sh
# Queda en ~/.local/bin/koma y en el menú de aplicaciones.
set -eu

fail() {
    echo "$1" >&2
    exit 1
}

download() {
    if command -v curl >/dev/null; then
        curl -fL --progress-bar -o "$2" "$1"
    else
        wget -q --show-progress -O "$2" "$1"
    fi
}

# Todo en una función: si la descarga de este archivo se corta, no corre nada.
main() {
    [ "$(uname -s)-$(uname -m)" = Linux-x86_64 ] ||
        fail "Koma se descarga solo para Linux de 64 bits (x86_64). / Koma is only available for 64-bit Linux (x86_64)."

    base=${KOMA_DESCARGA:-https://github.com/Quiettdesu/Koma/releases/latest/download}
    bin=$HOME/.local/bin
    mkdir -p "$bin"
    work=$(mktemp -d "$bin/.koma.XXXXXX")
    trap 'rm -rf "$work"' EXIT

    echo "Descargando Koma... / Downloading Koma..."
    for file in Koma-Linux.AppImage Koma-Linux.AppImage.sha256; do
        download "$base/$file" "$work/$file" ||
            fail "No se pudo descargar Koma. Probá de nuevo. / Koma could not be downloaded. Try again."
    done
    (cd "$work" && sha256sum -c --quiet Koma-Linux.AppImage.sha256) ||
        fail "La descarga llegó dañada. Probá de nuevo. / The download is damaged. Try again."

    chmod 755 "$work/Koma-Linux.AppImage"
    mv -f "$work/Koma-Linux.AppImage" "$bin/koma"
    "$bin/koma" --menu ||
        fail "Koma quedó en $bin/koma, pero no se pudo abrir: falta el paquete fuse3. / Koma is in $bin/koma but could not be opened: the fuse3 package is missing."
    echo "Listo: Koma ya está en el menú de aplicaciones. / Done: Koma is in your application menu."
}

main
