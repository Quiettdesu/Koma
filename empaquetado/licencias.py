"""Junta en un archivo las licencias de las bibliotecas que van dentro de Koma.

Uso, desde la raíz del repositorio: python3 empaquetado/licencias.py <salida>
"""

import json
import pathlib
import subprocess
import sys

metadata = json.loads(
    subprocess.check_output(
        ["cargo", "metadata", "--format-version", "1", "--locked", "--all-features"]
        + ["--filter-platform", "x86_64-unknown-linux-gnu"]
        + ["--filter-platform", "x86_64-pc-windows-msvc"]
    )
)
parts = ["Koma incluye estas bibliotecas / Koma includes these libraries.\n"]
for package in sorted(metadata["packages"], key=lambda item: (item["name"], item["version"])):
    if package["source"] is None:  # Koma: su licencia va aparte, en LICENSE.
        continue
    folder = pathlib.Path(package["manifest_path"]).parent
    parts.append(
        "=" * 72
        + f"\n{package['name']} {package['version']} - {package['license'] or 'ver abajo'}"
        + f"\n{package['repository'] or ''}\n"
    )
    # `openssl-src` trae la licencia de OpenSSL en una subcarpeta.
    for path in sorted([*folder.iterdir(), *folder.glob("openssl/LICENSE*")]):
        if path.is_file() and path.name.upper().startswith(
            ("LICENSE", "LICENCE", "COPYING", "COPYRIGHT", "NOTICE", "UNLICENSE", "OFL")
        ):
            parts.append(path.read_text(encoding="utf-8", errors="replace").strip() + "\n")
fonts = pathlib.Path("assets/fonts")
for path in sorted(fonts.glob("OFL-*.txt")):
    parts.append("=" * 72 + f"\n{path.stem}\n")
    parts.append(path.read_text(encoding="utf-8").strip() + "\n")
pathlib.Path(sys.argv[1]).write_text("\n".join(parts), encoding="utf-8", newline="\r\n")
