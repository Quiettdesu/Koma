#!/bin/sh
# Arma Koma-Linux.AppImage en la carpeta que se le pasa. Desde la raíz del repositorio:
#   docker run --rm -v "$PWD:/koma" -w /koma rust:1-bookworm empaquetado/linux/armar.sh descargas
# Se compila en Debian 12 porque lo que se compila ahí anda en cualquier Linux más nuevo.
set -eu

out=$(mkdir -p "$1" && cd "$1" && pwd)
root=$(cd "$(dirname "$0")/../.." && pwd)
work=$(mktemp -d)
app=$work/AppDir

# El programa que abre el AppImage. Al cambiar la versión se cambia la suma.
RUNTIME_URL=https://github.com/AppImage/type2-runtime/releases/download/20251108/runtime-x86_64
RUNTIME_SHA256=2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d

echo "== Herramientas"
sed -i 's/^Types: deb$/Types: deb deb-src/' /etc/apt/sources.list.d/debian.sources
apt-get update -q >/dev/null
apt-get install -qy --no-install-recommends dpkg-dev autoconf automake libtool squashfs-tools python3 zlib1g-dev \
    libxkbcommon0 libxkbcommon-x11-0 libxcb-xkb1 libx11-xcb1 libxcursor1 libxi6 \
    libxrender1 libxfixes3 libxext6 >/dev/null

echo "== Koma"
cd "$root"
# En una carpeta aparte: no pisa lo que se compila en la computadora.
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$root/target/descargas}"
cargo build --release --locked --features empaquetado
install -D -m 755 "$CARGO_TARGET_DIR/release/koma" "$app/usr/bin/koma"

echo "== bsdtar, para los .cbr: solo lo que Koma usa"
(
    cd "$work"
    apt-get source -qq libarchive >/dev/null
    cd libarchive-*/
    # Si no, make regenera a medias y mezcla dos versiones de libtool.
    autoreconf -fi >/dev/null
    ./configure -q --disable-shared --disable-bsdcpio --disable-bsdcat --disable-bsdunzip \
        --disable-acl --disable-xattr --without-bz2lib --without-libb2 --without-iconv \
        --without-lz4 --without-zstd --without-lzma --without-cng --without-nettle \
        --without-openssl --without-xml2 --without-expat >/dev/null
    make -j"$(nproc)" bsdtar >/dev/null
    install -D -s -m 755 bsdtar "$app/usr/bin/bsdtar"
    install -D -m 644 COPYING "$app/usr/share/doc/koma/libarchive.txt"
)

echo "== Lo demás"
mkdir -p "$app/usr/lib/xkb"
# Bibliotecas de ventana y teclado que algún escritorio no trae (ver AppRun).
while read -r package lib folder; do
    cp -L "/usr/lib/x86_64-linux-gnu/$lib" "$app/usr/lib/$folder"
    cp "/usr/share/doc/$package/copyright" "$app/usr/share/doc/koma/$package.txt"
done <<LIST
libxkbcommon0 libxkbcommon.so.0 xkb
libxkbcommon-x11-0 libxkbcommon-x11.so.0 xkb
libxcb-xkb1 libxcb-xkb.so.1 xkb
libx11-xcb1 libX11-xcb.so.1
libxcursor1 libXcursor.so.1
libxi6 libXi.so.6
libxrender1 libXrender.so.1
libxfixes3 libXfixes.so.3
libxext6 libXext.so.6
LIST
cp LICENSE "$app/usr/share/doc/koma/LICENSE.txt"
python3 empaquetado/licencias.py "$app/usr/share/doc/koma/LICENCIAS.txt"
install -m 755 empaquetado/linux/AppRun "$app/AppRun"
cp empaquetado/linux/koma.desktop assets/koma.png "$app/"
ln -s koma.png "$app/.DirIcon"

echo "== Koma-Linux.AppImage"
curl -fsSL -o "$work/runtime" "$RUNTIME_URL"
echo "$RUNTIME_SHA256  $work/runtime" | sha256sum -c --quiet
mksquashfs "$app" "$work/koma.squashfs" -root-owned -noappend -quiet -comp zstd -Xcompression-level 19
cat "$work/runtime" "$work/koma.squashfs" >"$out/Koma-Linux.AppImage"
chmod 755 "$out/Koma-Linux.AppImage"
(cd "$out" && sha256sum Koma-Linux.AppImage >Koma-Linux.AppImage.sha256)
rm -rf "$work"
ls -l "$out"
