# Consumo

`scripts/medir.sh` mide Koma y su Suwayomi; `KOMA_MEDIR=1` imprime cuánto tarda el
primer cuadro. Siempre con `cargo build --release`, los mismos archivos y la misma
ventana, **visible en pantalla**: si queda tapada o fuera de la vista, Wayland no
la dibuja y los números no sirven.

## Antes de las etapas (2026-12-31, base `46f7c44`)

Koma con datos aparte, un PDF de 60 páginas A4 y 30 tiras de 800×10000 px
generados para la prueba. RAM es PSS; la memoria de video es de `nvidia-smi`.
Es una sola pasada: tomar las diferencias chicas como ruido.

| Escenario | Koma RAM | Koma GPU | Java RAM |
| --- | --- | --- | --- |
| Biblioteca quieta, 5 min | 79–137 MiB | 262 MiB | 632 MiB |
| PDF en dos páginas, tras pasar 30 | 272 MiB | 782 MiB | 1015 MiB |
| Manhwa local, tras 20 páginas | 296 MiB | 726 MiB | 988 MiB |
| Volver a Biblioteca después de leer | 202 MiB | 48 MiB | 996 MiB |
| Explorar con Populares | pendiente | | |

CPU de Koma al quedar quieta: 0,0 %. Primer cuadro: 106–171 ms (una pasada dio
723 ms). Binario: 33,1 MiB (34 741 064 bytes).
