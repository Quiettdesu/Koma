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

## Después de las etapas (2026-12-31, `4fc9080`)

Una sola pasada corta, con los mismos archivos. La Biblioteca quieta se midió
a 1 minuto y no a 5.

| Escenario | Koma RAM | Koma GPU | Java RAM |
| --- | --- | --- | --- |
| Biblioteca quieta, 1 min | 197 MiB | 36 MiB | 619 MiB |
| PDF en dos páginas, tras pasar 30 | 144 MiB | 130 MiB | 579 MiB |
| Manhwa local, tras 20 páginas | 142 MiB | 172 MiB | 602 MiB |
| Volver a Biblioteca después de leer | 134 MiB | 20 MiB | 580 MiB |
| Explorar con Populares | pendiente | | |

CPU de Koma al quedar quieta: 0,0 %. Primer cuadro: 88–129 ms. Binario:
21,3 MiB (22 359 912 bytes).

El apagado de Suwayomi a los 20 minutos solo está probado con reloj simulado.

### Biblioteca quieta, comparada en las mismas condiciones

La fila de la Biblioteca quieta de las dos tablas no se puede comparar: repetida
una detrás de otra, con Suwayomi activo, la versión de antes tampoco vuelve a
dar 79–137 MiB.

| Koma a los 4 min | `46f7c44` | `4fc9080` |
| --- | --- | --- |
| RAM | 181 MiB | 141 MiB |
| de eso, propia (`Pss_Anon`) | 70 MiB | 44 MiB |
| Video | 262 MiB | 36 MiB |

Para comparar dos versiones hay que medirlas seguidas: la RAM de las
bibliotecas compartidas (LLVM, controlador de video) depende de qué más esté
abierto.
