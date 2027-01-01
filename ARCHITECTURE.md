# Arquitectura de Koma v0.2

## Alcance

Koma es un lector nativo de manhwas, mangas y libros para Windows y Linux con
funcionamiento local completo y una integración opcional con un servidor
**Suwayomi** externo:

1. **Biblioteca local, marcadores e historial:** escanear una carpeta, detectar
   carpetas con imágenes, `.cbz`, EPUB y PDF, mostrar portadas 2:3 recortadas al centro y
   persistir progreso. Incluye pestañas **Biblioteca**, **Siguiendo**
   (series remotas) e **Historial** (capítulos remotos y títulos locales
   abiertos). Funciona sin red y aunque Suwayomi no esté instalado o apagado.
2. **Lector Webtoon continuo:** columna centrada con ancho fijo (80 % por defecto)
   (márgenes oscuros laterales), scroll vertical continuo que encadena el
   capítulo siguiente con un separador sutil, botones Anterior/Siguiente,
   controles de zoom en porcentaje (`−`/`+`, `Restablecer (80%)`/`Reset (80%)`,
   pasos de 5 %) y `Ctrl + rueda` anclado al puntero. Sirve para ítems locales
   (encadenados con los de su misma carpeta) y capítulos remotos.
3. **Explorar:** un selector **Manga | Libros**. Libros recorre catálogos OPDS
   (ver «Libros EPUB y OPDS»). Manga usa Suwayomi: catálogo agregado y balanceado de fuentes
   preferidas, búsqueda, recientes, grilla/lista persistente, overlay de
   bookmark/lectura rápida y detalle estilo Tachimanga con metadatos, géneros,
   «Seguir», grupo de traducción, marcar leídos, CTA, filtros/orden de capítulos y progreso.
4. **Navegación y Extensiones:** el menú lateral es **Biblioteca | Explorar
   | Extensiones | Ajustes**. **Extensiones** enfoca actualizaciones pendientes
   (con «Actualizar todo» y salto directo a Instaladas si no hay updates),
   instaladas con acciones rápidas y disponibles priorizadas por idioma de UI e
   idiomas preferidos (`multi`/`all` incluidos).
5. **Primer arranque y Ajustes:** bienvenida (`onboarding/`) de idioma
   (Español/English), tema (Claro/Oscuro/Sistema con detección del SO y fallback
   oscuro), acento, carpeta de lecturas y repositorio de extensiones, reabrible
   desde **Ajustes**. El repositorio es opcional y Koma no trae ninguno (se pega la URL); sin conexión queda en
   `pending_repository` y Koma lo agrega cuando puede. El fondo se queda quieto
   si el sistema pide movimiento reducido. Ajustes tiene cinco pestañas: Estilo,
   Lectura, Biblioteca, **Fuentes** (tiendas `index.pb`, catálogos OPDS, filtro
   18+ y, en «Avanzado», el servidor Suwayomi y las URLs Koma v0.1) y
   Conexiones.

Koma es un **cliente HTTP/GraphQL** y, además, puede actuar como supervisor del
proceso Suwayomi-Server externo: si está activado el inicio automático, lo
lanza al abrir Koma (descargando el JAR oficial si hace falta) y lo termina al
cerrar la aplicación. No incrusta Java ni extensiones, no habla SQLite, no usa
WebView, runtimes JS/Lua ni `wgpu`. Tampoco modifica la biblioteca del
servidor (los capítulos descargados los guarda Suwayomi; Koma solo tiene una
caché temporal acotada en disco) y no soporta Basic Auth en v0.2 (un HTTP 401 se
informa con un mensaje claro). Si ya hay un Suwayomi corriendo en la URL configurada, Koma lo usa
como cliente sin apropiarse de su proceso.

## Stack

- Rust stable (`1.100.0` en el entorno de desarrollo), edición 2024.
- `eframe`/`egui` `0.38` con backend OpenGL `glow` y features mínimas
  (`default_fonts`, `clipboard`, `glow`, `wayland`, `x11`). Sin `wgpu` ni
  `accesskit`. `clipboard` habilita copiar/pegar (Ctrl+V) en los campos de
  texto.
- `image` con solo `jpeg`, `png` y `webp` (las páginas y portadas de Suwayomi
  suelen ser WebP); `zip` con solo `deflate-flate2`.
- `serde`/`serde_json` para JSON, `natord` para orden natural, `rfd` para el
  selector nativo de carpetas y `chrono` para `updated_at` (RFC 3339 UTC).
- `reqwest` `0.13` con `default-features = false` y solo `blocking`, `json` y
  `native-tls`. Todas las peticiones se ejecutan en hilos de trabajo; el hilo
  de UI nunca bloquea esperando red.
- `hayro` para leer y dibujar PDF, en Rust puro y sin biblioteca externa.
- `quick-xml` para OPF, NCX, XHTML, Atom y OpenSearch.
- `sha2` para verificar el SHA-256 del JAR oficial de Suwayomi descargado.
  `libc` (Unix) para `SIGTERM` y `PR_SET_PDEATHSIG`; `windows-sys` (Windows)
  para Job Objects con `KILL_ON_JOB_CLOSE`.

## Módulos

```text
src/
├── main.rs              arranque de eframe y ventana (sin decoración del sistema)
├── settings_view.rs     pantalla de Ajustes, por pestañas
├── app.rs               KomaApp: navegación (Biblioteca/Explorar/Extensiones/
│                        Ajustes), asistente inicial, tema/idioma, pestañas de
│                        Biblioteca, toasts, autoguardado y coordinación del lector
├── core/
│   ├── cache.rs         DiskCache: bytes en disco con escritura atómica y LRU
│   ├── models.rs        LibraryItem (+ opened_at), ItemType, LibraryData,
│   │                    RemoteProgress/RemoteBookmark y agrupación de historial
│   ├── settings.rs      AppSettings/Language/ThemePreference/AccentColor, zoom
│   │                    cuantizado
│   ├── library.rs       escaneo, CBZ, tipo inferido, fusión y normalización
│   ├── comicinfo.rs     lee `ComicInfo.xml`
│   ├── pdf.rs           PdfDoc: páginas, dibujo e índice de un PDF
│   ├── rar.rs           CBR: lista y lee páginas con `bsdtar`
│   ├── xml.rs           ayudas de XML: codificación, atributos y entidades
│   ├── shelf.rs         búsqueda, orden y filtros por tipo y categoría de la biblioteca
│   ├── history.rs       pila de Atrás y Adelante
│   ├── backup.rs        copia de seguridad en un solo JSON
│   ├── sync.rs          progreso y marcadores entre equipos por carpeta compartida
│   ├── storage.rs       rutas nativas (datos y caché), normalización Windows,
│   │                    JSON atómico
│   └── workers.rs       BgPool: pool mínimo de hilos para trabajos bloqueantes
├── ui/
│   ├── theme.rs         Palette claro/oscuro, acentos, glass, sombras, radios,
│   │                    movimiento y detección de tema del SO
│   ├── shell.rs         menú lateral: marca, Atrás/Adelante y secciones
│   ├── i18n.rs          Language y detección de extensiones multi-idioma
│   ├── text.rs          fuentes propias y de respaldo, emojis, Markdown → egui
│   ├── toast.rs         Toasts apilables (abajo al centro, cierre manual)
│   ├── window.rs        botones de ventana e iconos, arrastre y bordes de tamaño
│   └── widgets.rs       portadas 2:3 crop-to-fill, placeholder ajustado, chips,
│                        barras de progreso
├── reader/
│   ├── source.rs        PageSource (Folder | Cbz | Rar | Pdf | Remote), dimensiones, huella
│   │                    de portada y decodificación
│   ├── epub.rs          EpubDoc: OPF, índice y XHTML reducido a bloques de texto
│   ├── book.rs          BookReader: lectura de EPUB en una columna, por capítulos
│   ├── chrome.rs        barra superior, panel inferior y tira de páginas
│   ├── options.rs       avance automático, filtros y cuándo se ven los controles
│   ├── highlight.rs     resaltador: trazos sobre páginas y tramos de texto en EPUB
│   ├── keys.rs          Atajos que se pueden cambiar
│   ├── help.rs          Ayuda de atajos (`?`), donde se cambian
│   ├── marks.rs         Ventana de marcadores con nota
│   ├── page_image.rs    Página decodificada: bordes lisos e inversión
│   ├── cache.rs         PageCache (tiles + evicción), CoverCache (LRU 2:3 con
│   │                    respaldo opcional en disco)
│   ├── view/paged.rs    modo paginado: pliegos, ajuste, teclas, rueda y clic
│   └── view.rs          ReaderState: columna centrada de ancho fijo con zoom, ítems
│                        continuos (páginas/separadores), cola priorizada de
│                        páginas, caché en disco, capítulo siguiente, progreso
├── explore/
│   ├── mod.rs
│   ├── books.rs         sección Libros: catálogos OPDS, ficha y descarga
│   ├── chapters.rs      una versión por número de capítulo y orden de lectura
│   ├── updates.rs       capítulos nuevos de las series seguidas (BgPool de 2)
│   ├── downloads.rs     estado de descargas y pestaña «Descargas»
│   └── view.rs          Explorar: catálogo agregado, grilla/lista compacta,
│                        overlay sin reallocación, detalle Tachimanga y capítulos
└── repos/
    ├── store.rs         ReposStore (config Suwayomi + URLs v0.1) y validación
    ├── opds.rs          cliente OPDS 1.2 y 2.0: feeds, búsqueda y descarga de EPUB y PDF
    ├── anilist.rs       cuenta de AniList (flujo implícito; recibe el token en
    │                    127.0.0.1:7823 solo mientras se autoriza), vínculos (solos si no hay
    │                    duda; si la hay, ventana «Elegir»), pendientes y envío de a
    │                    un pedido, con espera sin conexión o ante un 429;
    │                    guarda `anilist.json` (con el token, 0600) fuera de la copia de
    │                    seguridad y de la sincronización
    ├── suwayomi.rs      SuwayomiClient (GraphQL), modelos (contentWarning,
    │                    genre, status, sourceId), errores con timeouts y
    │                    SuwayomiController (acciones, avisos, arranque/parada)
    ├── process.rs       ciclo de vida de Suwayomi-Server: descarga verificada del
    │                    JAR, comando headless, ManagedProcess y parada ordenada
    ├── images.rs        RemoteImageCache compartida: LRU de texturas, cola con
    │                    prioridad visible/prefetch, cancelación por época, caché
    │                    en disco y recorte 2:3
    ├── settings.rs      RepoSettings: pestaña «Fuentes» de Ajustes
    └── view.rs          ExtensionsView: Actualizaciones / Instaladas / Disponibles,
                         «Actualizar todo», idiomas preferidos y acciones
docs/
└── repo-spec.md         contrato de repositorios JSON (schema_version 1, v0.1)
```

## Datos y persistencia

Directorio de datos:

- Linux: `$XDG_DATA_HOME/koma` o `~/.local/share/koma`.
- Windows: `%APPDATA%\Koma` o `%USERPROFILE%\AppData\Roaming\Koma`.
- Respaldo: `./.koma`.

Dentro del directorio de datos de Koma, `suwayomi/` es la raíz del servidor
administrado: contiene `bin/Suwayomi-Server.jar`, la base de datos y
extensiones de Suwayomi, `server.conf`, y `suwayomi.log` con la salida del
proceso.

`books/` contiene los EPUB y PDF bajados de catálogos OPDS. Es una carpeta más de la
Biblioteca, no una caché: Koma no la borra sola.

La carpeta `cache/` guarda exclusivamente datos regenerables con límite de
tamaño y expulsión LRU por fecha de uso (las escrituras son temporales +
`rename`; los archivos se nombran con SHA-256 de la clave):

| Subcarpeta | Contenido | Límite total | Límite por entrada |
| --- | --- | --- | --- |
| `cache/images/` | bytes originales de portadas e iconos remotos | 96 MiB | 8 MiB |
| `cache/pages/` | bytes originales de páginas de capítulos remotos | 256 MiB | 32 MiB |
| `cache/covers/` | miniaturas JPEG 2:3 (320×480) de portadas locales | 64 MiB | 2 MiB |

Las entradas que superan el límite por entrada no se escriben a disco (se
decodifican igual en memoria). La caché se puede borrar con Koma cerrado sin
perder progreso, ajustes ni biblioteca. `cache/archives/` guarda el CBR abierto
en el lector (ver abajo) y se borra al cerrarlo.

`library.json` lo escribe un hilo aparte (`Saver`), en orden. Las portadas
locales también se preparan fuera del hilo de interfaz. En Linux con glibc,
`main.rs` limita las arenas (`mallopt`) y llama a `malloc_trim` al cerrar un libro.

Toda escritura de `library.json`, `repos.json` y `settings.json` pasa por
`core/storage.rs::save_json`, que escribe `.<nombre>.tmp`, lo sincroniza a
disco y luego hace `rename` atómico. Un corte de energía o un cierre forzado no
deja el archivo truncado. Un JSON corrupto no impide arrancar: `load_json` lo
aparta como `<nombre>.danado-<fecha>`, se muestra un toast con esa ruta y se
parte de una estructura vacía. Si falla el guardado de `library.json` se
reintenta cada 30 s; el de `settings.json`, con el próximo cambio o al salir.

### `library.json`

```json
{
  "items": [
    {
      "id": "8f2c1d3a4b5c6d7e",
      "title": "Solo Leveling",
      "path": "C:/Libros/Solo Leveling",
      "type": "manhwa",
      "last_chapter": null,
      "last_page": 12,
      "total_pages": 120,
      "updated_at": "2026-12-29T18:30:00Z",
      "opened_at": "2026-12-30T03:10:00Z"
    }
  ],
  "remote_progress": [
    {
      "server": "http://127.0.0.1:4567",
      "chapter_id": 34,
      "manga_id": 13,
      "title": "Overgeared — Chapter 0 - Prologue",
      "last_page": 1,
      "total_pages": 19,
      "updated_at": "2026-12-30T03:20:00Z"
    }
  ],
  "remote_bookmarks": [
    {
      "server": "http://127.0.0.1:4567",
      "manga_id": 13,
      "source_id": 6247824327199706550,
      "title": "Overgeared",
      "thumbnail_url": "/api/v1/manga/13/thumbnail",
      "author": "Park Saenal",
      "description": "**Rank:** 9…",
      "genre": ["Acción", "Fantasía"],
      "status": "ONGOING",
      "updated_at": "2026-12-30T03:15:00Z",
      "seen": ["n:1", "n:2"]
    }
  ],
  "remote_read": [
    { "server": "http://127.0.0.1:4567", "manga_id": 13, "chapters": [101, 102] }
  ]
}
```

- `items[].id`: FNV-1a de 64 bits (16 hex) de la ruta canónica normalizada. Es
  estable mientras el archivo o carpeta no se mueva.
- `items[].path`: ruta absoluta con separadores `/`. En Windows se quita el
  prefijo verbatim `\\?\` y se aceptan `/` y `\` al leer; `path_from_storage`
  los unifica a `\` para `PathBuf`. Al cargar, las rutas se normalizan y los
  `id` se recalculan, fusionando duplicados que solo difieran en separadores.
- `type`: `manhwa`, `manga` o `book`. Se infiere del título: contiene `manga`
  → `manga`; contiene `book`, `libro`, `novela` o `novel` → `book`; el resto es
  `manhwa`.
- `last_page`: índice 0-based de la página más arriba visible; al llegar al
  final se registra la última página aunque sea más corta que la ventana.
- `total_pages`: cantidad de páginas detectadas. En un EPUB son sus capítulos y
  `last_page` es el capítulo actual.
- `chapter_permille` (opcional, solo EPUB): milésimas leídas del capítulo actual;
  no depende del tamaño de letra ni del ancho de la ventana.
- `author` (opcional): autor leído de los metadatos del EPUB.
- `updated_at`: RFC 3339 UTC; cambia al actualizar progreso o metadatos.
- `opened_at` (opcional): última vez que el ítem se abrió en el lector local.
  Se omite del JSON mientras sea `null`, así los archivos existentes no cambian
  de forma; es el criterio de presencia en **Historial**. «Quitar» una entrada
  local solo vuelve a poner `opened_at = null` (no borra el ítem ni su
  progreso); «Limpiar historial» hace lo mismo con todos los ítems locales.
- `remote_progress`: progreso **local** de capítulos remotos leídos vía
  Suwayomi, identificado por `(server, chapter_id)` y deduplicado al cargar.
  `server` es la URL normalizada de la instancia. Se guarda cada 5 s
  como mucho y se vacía a disco al volver o cerrar; nunca se envía al servidor.
  Cada capítulo abierto se registra desde el primer frame del lector, incluso
  en la página 0. `updated_at` cambia al avanzar de página y también al
  reabrir un capítulo guardado, para que ese capítulo encabece el historial de
  su serie. **Historial** agrupa por `(server, manga_id)` y muestra una sola
  fila por serie con el capítulo más reciente; quitarla elimina todos los
  `remote_progress` de esa serie y limpiar el historial vacía la lista completa.
- `remote_bookmarks`: series remotas que seguís, pestaña **Siguiendo** (bookmark
  local con metadatos para mostrar la grilla y abrir el detalle sin red hasta
  ese punto). Se identifica por `(server, manga_id)` y no modifica la biblioteca
  del servidor. `seen` (opcional) son los capítulos ya vistos, por número
  (`n:12.5`) o por ID si no tienen; la primera consulta lo fija y abrir el
  detalle lo completa. La diferencia con lo que lista la fuente es el contador
  de novedades. `latest` y `checked_at` guardan la última consulta, que se
  repite al conectar Suwayomi si pasaron 6 horas, o siempre con «Buscar
  novedades».
- `remote_read`: capítulos leídos (marcados a mano o terminados), aparte de
  `remote_progress` para no mover el Historial. Un capítulo cuenta como leído
  si lo está cualquiera de sus versiones. «No leído» además borra el progreso
  terminado de ese capítulo.
- `merge_scan` y `normalize_loaded_library` preservan `remote_progress`,
  `remote_bookmarks`, `remote_read` y `opened_at`. Los archivos anteriores sin estos campos
  cargan con listas vacías / `opened_at = null`.
- `marks`: marcadores por id de ítem (página o capítulo, milésimas y nota).
  Quedan aunque se quite el título y van en la copia de seguridad.
- `marks_at`: último cambio de los marcadores de cada ítem; al sincronizar gana
  la lista más nueva.
- `library_roots`: carpetas elegidas con «Elegir carpeta»; «Actualizar» las
  vuelve a escanear.

### `settings.json`

```json
{
  "language": "es",
  "theme": "system",
  "accent": "orange",
  "onboarding_done": true,
  "preferred_languages": ["en"],
  "show_adult": false,
  "explore_grid": true,
  "reader_page_zoom": 0.80,
  "reader_scroll_step": 0.85,
  "reader_wheel_step": 0.15,
  "paged_series": {
    "local:/ruta/a/la/serie": { "rtl": true, "double": false, "fit": "height", "shift": false }
  }
}
```

- `language`: `es` (Español, por defecto) o `en` (English). Se aplica a toda la
  interfaz mediante `Language::pick(es, en)`; el idioma de UI es siempre el
  primero en la prioridad de fuentes/extensiones.
- `theme`: `light`, `dark` o `system` (por defecto). En Windows se consulta
  `AppsUseLightTheme` en el registro; en Linux `gsettings`/`gtk-theme` y
  `settings.ini`; si no se puede detectar, se usa oscuro.
- `accent`: `amber` (por defecto; también se lee `orange`, su nombre anterior),
  `tangerine`, `sand`, `indigo`, `blue`, `teal`, `green` o `pink`. Un nombre
  desconocido se lee como `indigo`.
- `onboarding_done`: `false` muestra el asistente inicial de idioma, tema y acento.
- `preferred_languages`: códigos cortos normalizados (sin duplicados ni el
  idioma de UI) usados para priorizar extensiones/fuentes disponibles.
- `show_adult`: incluye fuentes/extensiones con `contentWarning` `NSFW` o
  `MIXED` en Explorar y en extensiones disponibles; por defecto está oculto.
- `explore_grid`: `true` = grilla (por defecto), `false` = lista.
- `explore_books`: `true` abre Explorar en Libros; por defecto, `false` (Manga).
- `book_style`: `font_size` (13–34), `line_spacing` (1.2–2.2), `width` (22–62
  letras «m», por defecto 34) y `font` (`sans` | `serif` | `mono`) de los EPUB.
  La serif es la primera instalada (Liberation, DejaVu o Noto; Georgia en
  Windows); si no hay, se ve como sans.
- `reader_page_zoom`: zoom de columna en `0.50..=2.00`, cuantizado a pasos de
  5 %, por defecto `0.80`. El 100 % son 900 puntos lógicos, limitados al ancho
  de la ventana. El antiguo `reader_zoom` (porcentaje de la ventana) se ignora.
- `reader_scroll_step`: fracción de la ventana (`0.25..=1.00`, por defecto
  `0.85`) que avanzan `J`/`K`, las flechas, `Espacio`/`AvPág` y, hacia atrás,
  `Shift+Espacio`/`RePág`, con desplazamiento suave. `Inicio`/`Fin` van a los
  extremos del capítulo; `Esc` sale de pantalla completa o, si no la hay,
  cierra el lector.
- `reader_wheel_step`: fracción de la ventana (`0.05..=0.50`, por defecto
  `0.15`) que avanza cada muesca de la rueda. El touchpad no se escala. Ambos
  se ajustan en **Ajustes → Lectura**.
- `paged_series`: series que se leen en modo paginado. La clave es `local:<carpeta contenedora>` o
  `remote:<servidor>:<manga_id>`; el valor guarda dirección (`rtl`), doble
  página (`double`) y ajuste (`fit`: `height` | `width`).
- `shortcuts`: atajos del lector cambiados (acción → nombre de tecla de egui,
  p. ej. `"down": "S"`); los que no están usan el original. Flechas, AvPág,
  RePág, Espacio, Inicio, Fin, Esc, zoom y `?` son fijos.
- `sync_dir`: carpeta compartida. `core/sync.rs` escribe `koma-sync-<equipo>.json`
  (el nombre del equipo está en `device_id`, fuera de la copia de seguridad), lee
  los de los demás y aplica el progreso y los marcadores más nuevos. Sincroniza al
  arrancar, al importar, al salir del lector y al cerrar.
- `continuous_series`: series en las que se eligió lectura continua a mano.
  Una serie que no está en ninguna de las dos abre paginada si es un manga
  local sin tiras largas, y continua en los demás casos.
- `cropped_series`: series que se muestran sin sus bordes lisos, con las mismas
  claves que `paged_series`.
- `reader_view`: `filter` (`off` | `dim` | `warm` | `invert`; un nombre
  desconocido se lee como `off`), `background` (`auto` | `black` | `gray` |
  `sepia`: alrededor de las páginas y hoja de los libros) y `auto_seconds` (`2..=60`, por defecto 12).
- `chapter_groups`: grupo de traducción elegido por serie (`<servidor>|<manga_id>`).
  Sin elección se usa el grupo con más capítulos; donde el elegido no tiene un
  capítulo se usa otro. Se lista una sola versión por número y la lectura
  continua sigue esa lista.

### `repos.json`

```json
{
  "suwayomi": {
    "enabled": true,
    "url": "http://127.0.0.1:4567",
    "auto_start": true,
    "executable": ""
  },
  "repos": [
    "https://ejemplo.org/koma/index.json"
  ],
  "opds": [
    { "name": "Project Gutenberg", "url": "https://www.gutenberg.org/ebooks.opds/" }
  ]
}
```

- `suwayomi.enabled` (por defecto `true`) y `suwayomi.url` (por defecto
  `http://127.0.0.1:4567`) se validan y normalizan sin barra final; se aceptan
  `http://`/`https://` con host y subruta opcional (p. ej. detrás de un proxy
  inverso), sin usuario/contraseña, query ni fragmento.
- `suwayomi.auto_start` (por defecto `true`) activa el arranque y la parada
  automáticos del proceso local. `suwayomi.executable` (vacío por defecto) es
  una ruta opcional a un `.jar` o ejecutable de Suwayomi; si está vacío se usa
  `suwayomi/Suwayomi-Server.jar` junto al ejecutable de Koma y, si no está, el
  JAR oficial administrado por Koma. `suwayomi/jre/bin/java` (`java.exe` en
  Windows), junto al ejecutable, tiene prioridad sobre el Java del sistema.
  Las descargas de Koma no los traen (ver [Empaquetado](#empaquetado)). Los archivos de v0.2 sin estos campos
  cargan con `auto_start = true` y `executable = ""`.
- Los archivos de v0.1 (`{"repos":[...]}`) se migran al cargar con la
  configuración Suwayomi por defecto; la lista `repos` se conserva como
  «URLs Koma locales (v0.1)» y no se usa para extensiones de Suwayomi.
- `opds`: catálogos de libros. Se aceptan `http://`/`https://` sin
  usuario/contraseña ni repetidos.
- Koma no descarga índices Mihon/Tachiyomi ni JSON de `repos`: las URLs de
  tiendas de extensiones se envían al servidor Suwayomi para que él las
  administre.

## Biblioteca local

- `rfd::FileDialog::pick_folder()` elige la raíz.
- Además de carpetas se suman archivos sueltos: «Abrir archivo», argumentos de la
  línea de comandos o soltarlos en la ventana sin un lector abierto (winit no
  avisa de eso en Wayland). Los tres pasan por `import_paths`; un único archivo
  además se abre.
- Que un cómic sea ZIP o RAR lo decide su cabecera, no la extensión. Los RAR se
  abren con `bsdtar` (en Windows, `tar.exe`): el lector lo corre una vez y
  pasa el archivo entero a un ZIP sin compresión en `cache/archives/` (tope de
  1 GiB, se borra al cerrar), sin escribir en disco las rutas de adentro.
  Portadas, `ComicInfo.xml` y los CBR que superan el tope leen de a una
  página, con un proceso cada una.
- El escaneo corre en otro hilo y no vuelve a abrir los archivos con el mismo
  tamaño y fecha (`stamp` en `library.json`).
- El escaneo es recursivo sin seguir symlinks. Cada carpeta con imágenes
  directas es un ítem; cada `.cbz`, `.cbr`, `.epub` o `.pdf` encontrado es otro ítem. Se ignoran nombres
  ocultos y `__MACOSX`.
- Imágenes soportadas: `.jpg`, `.jpeg`, `.png`, `.webp` (sin distinguir
  mayúsculas). Páginas de carpeta y entradas de CBZ se ordenan con
  `natord::compare_ignore_case` (`1, 2, 10`).
- Portada = primera página. Se recorta al centro a relación **2:3**, se reduce
  a 320×480 y se guarda en una caché LRU de 96 texturas (≈59 MiB máx.). La
  miniatura también se persiste como JPEG en `cache/covers/` con una clave que
  incluye una huella (tamaño + mtime) de la primera página o del CBZ, de modo
  que los arranques siguientes la leen de disco sin recodificar la imagen. Solo
  se cargan portadas de tarjetas visibles. Las portadas remotas pasan por el
  mismo recorte `cover` (sin franjas ni deformación) en `RemoteImageCache` y en
  el pintor `paint_cover_fill`. Sin imagen se dibuja un ícono con el título,
  que ajusta tamaño y líneas al ancho disponible (en miniaturas de 48×72,
  solo el ícono).
- Las tarjetas locales muestran tipo, página actual/total y acción
  Leer/Continuar; abrir un ítem actualiza `opened_at` para el historial.
- `ComicInfo.xml` (hasta 1 MiB) manda sobre lo inferido del nombre: `Series` +
  `Number` o `Title` para el título, `Writer` para el autor, y `Manga`,
  `Genre` y `Tags` para el tipo (manga o manhwa). En los ya importados se
  aplica al reescanear.
- `merge_scan` fusiona por `id`: conserva `last_page` (lo ajusta si el capítulo
  se acortó) y no duplica ítems al reescanear.
- `sync_root` recuerda la carpeta y quita los ítems de ella que ya no existen en
  disco. Un escaneo sin resultados (disco sin montar) no quita nada.
- «Opciones → Quitar» en una tarjeta saca ese ítem, o todos los de su carpeta, sin borrar
  archivos; volver a escanear la carpeta los agrega de nuevo, sin progreso.

### PDF

- Un PDF es siempre de tipo libro y no se encadena con los demás archivos de su
  carpeta.
- Cada página se dibuja al ancho con que se ve (en pasos de 256 px, hasta 2000,
  y 8000 px de alto como máximo) en un hilo propio del documento, dueño de la
  `RenderCache` de hayro, que se renueva cada 50 páginas. Pasa por el mismo
  `PageCache` que las imágenes. El archivo entero queda en memoria mientras el
  libro está abierto (límite 1 GiB).
- El lector suma el campo «Página» y, si el PDF trae índice, el menú «Índice».
- Un PDF dañado o protegido con contraseña se omite al escanear, con aviso; los
  fallos internos de la biblioteca de PDF se capturan para no cerrar la app.
- No hay búsqueda ni copia de texto.

### Libros EPUB y OPDS

- `EpubDoc` (EPUB 2 y 3) guarda solo metadatos, índice (nav o NCX) y orden de
  lectura; cada capítulo se lee del ZIP en un hilo y se reduce a párrafos,
  títulos, listas, citas e imágenes. No se interpreta CSS ni scripts, y un libro
  con DRM se rechaza con un aviso.
- `BookReader` compone el texto con egui en una columna de unos 65–70 caracteres.
  El progreso es capítulo + milésimas, por el mismo guardado atómico de siempre.
- `repos/opds.rs` devuelve un `Feed` con entradas y URLs absolutas. `parse_feed`
  elige el formato: `parse_atom` lee OPDS 1.2 y `parse_json` OPDS 2.0. Las
  rarezas de Gutenberg viven en `adapt_gutenberg`.
- De un grupo de OPDS 2.0 se muestra el enlace a su sección, no los libros que
  adelanta. Préstamos, muestras y audiolibros no cuentan como descarga.
- La búsqueda usa el enlace `search` del feed (OpenSearch o plantilla). Si un
  catálogo no lo ofrece, el campo queda desactivado.
- `BooksView` pide las páginas en hilos con un contador de generación: cambiar de
  página descarta lo viejo. Las descargas siguen aunque cambies de sección.
- El libro se baja a un temporal en `books/`, se valida y se renombra. Si hay EPUB
  y PDF se baja el EPUB. Si un EPUB no trae portada, la del catálogo se guarda al
  lado como `.<archivo>.cover`.
- Un PDF bajado se llama `Título - Autor [código].pdf`; el escaneo quita el
  código del título.
- Las portadas del catálogo usan la misma `RemoteImageCache` que Suwayomi.

### Búsqueda, categorías y copia de seguridad

Biblioteca y Siguiendo se filtran por título (sin distinguir acentos) y
categoría, y se ordenan según `library_sort` de `settings.json`
(`core/shelf.rs`). Las categorías viven en `library.json` (`categories`:
nombre → claves `local:<id>` o `remote:<servidor>:<manga_id>`). Se crean y
asignan desde el menú de cada tarjeta (clic derecho u «Opciones»), que se
cierra solo al hacer clic afuera.

`core/backup.rs` junta biblioteca y ajustes en un JSON. Restaurar valida el
archivo, pide confirmación y antes guarda lo actual en `backups/` dentro de la
carpeta de datos. No incluye `repos.json`, archivos ni descargas; las series
seguidas dependen de la instancia de Suwayomi y los libros, de sus rutas.

## Lector Webtoon (local y remoto)

- Un ítem local se abre en segundo plano (`LocalOpening`); la Biblioteca muestra
  «Abriendo…» y cambiar de sección cancela la apertura.
- `PageSource` abstrae carpeta, CBZ, PDF o capítulo remoto (`Remote { pages }` con
  URLs absolutas). Los ítems locales leen las dimensiones de todas las páginas
  al abrir (cabeceras; en CBZ se descomprimen como máximo 64 KiB por entrada y
  se reintenta con la página completa si hace falta) para conocer la altura
  exacta antes de dibujar.
- `ReaderLayout` apila ítems (páginas y separadores de capítulo). El ancho de
  columna es `min(900 × zoom, ancho_viewport)` (zoom por defecto `0.80`) y se centra dentro
  del viewport con márgenes oscuros laterales; la página mide `ancho_columna ×
  (alto_imagen / ancho_imagen)`. Los separadores miden 64 px. Al cambiar ancho,
  zoom o dimensiones reales se recalcula el layout anclando el ítem y fracción
  visibles.
- **Capítulos locales:** los ítems que comparten carpeta padre forman una serie
  (orden natural por nombre). El siguiente se carga al acercarse al final y el
  progreso se guarda en el ítem del capítulo visible. El Historial muestra una
  fila por carpeta (la del último capítulo abierto) y **Quitar** saca la serie. Obras sueltas guardadas en
  la misma carpeta también se encadenan.
- `ScrollArea::show_viewport` solo pinta los ítems visibles y llama a
  `allocate_space` con la altura total. El scroll es vertical continuo, sin
  márgenes entre páginas.
- **Zoom:** un único porcentaje visible (`80%` por defecto), botones `−`/`+`
  (pasos de 5 %, límites 50–200 %), botón `Restablecer (80%)`/`Reset (80%)` y
  `Ctrl + rueda` (también pinza) que acumula el delta suavizado de egui y lo
  aplica en pasos de 5 % manteniendo anclado el ítem y la fracción bajo el
  puntero. El ancho de columna es `min(900 × zoom, ancho_viewport_lógico)`, aplicado una
  sola vez en puntos de egui; nunca se multiplica por `pixels_per_point`/DPI.
  El zoom elegido vuelve a la app para persistirse en `settings.json`.
  `Ctrl +`/`−`/`0` (o `+`/`−`/`0` solos) cambian solo el zoom del lector: se
  consumen antes de que egui escale toda la interfaz.
- **Caché de páginas:** las páginas remotas se leen primero de `cache/pages/`
  (bytes originales, LRU 256 MiB) antes de pedirlas por HTTP y se guardan al
  descargarlas; luego se suben a `PageCache` en memoria/tiles. La cola de
  descarga separa páginas visibles (prioridad alta) de prefetch (prioridad
  baja): una página prefetcheada se promueve si pasa a visible, el prefetch
  pendiente se descarta al saltar de capítulo y los resultados viejos se
  ignoran por id. Se cargan las páginas visibles, un pliego atrás y dos adelante
  (en continuo, 1 y 2 páginas). Límite blando: 28 páginas y 160 MiB, mipmaps
  incluidos. La evicción nunca toca la visible ni la de cada lado; expulsa
  primero la más lejana y, en empate, la menos usada recientemente. Lo expulsado
  no se vuelve a precargar hasta cambiar de página.
- Las imágenes más de 1,5 veces más anchas que lo que se ve se reducen en el
  hilo de trabajo. Al cambiar el zoom se vuelve a pedir la página y se muestra
  la anterior mientras tanto.
- Las imágenes más anchas que `max_texture_side` se reducen; las tiras más altas
  se dividen en tiles verticales de hasta 4096 px para no exceder el límite de
  textura de la GPU. Tanto páginas locales como remotas usan la misma
  `PageCache`.
- Una página corrupta se muestra como tarjeta de error; no cancela el capítulo.
- Atajos: `J`/`↓` avanzan y `K`/`↑` retroceden un 85 % de la altura visible;
  `F` alterna pantalla completa (`ViewportCommand::Fullscreen`); `Esc` sale de
  pantalla completa; sin pantalla completa, guarda y vuelve a Biblioteca (local)
  o a Explorar (remoto). `F11` es fija y vale en toda la app
  (`ui::window::fullscreen_key`): lo que se pone con ella sigue al cerrar el
  lector, lo que se pone con `F` no.
- Controles (`chrome.rs`): flotan sobre la página, así mostrarlos no mueve el
  texto. `options::Controls` decide: la barra superior aparece con el mouse
  arriba y el panel inferior con el mouse abajo; los dos se ven 3 s al abrir,
  con un menú abierto, con el foco del teclado o fijados con `H`. El panel tiene
  la tira (un tramo por página, o una barra continua si no entran; en EPUB, un
  tramo por sección) y abajo modo, zoom, resaltador, filtros, marcadores e
  índice.
- Posición exacta: además de la página se guarda qué milésima de ella quedó
  arriba (`chapter_permille` local, `permille` remoto). Al reabrir se vuelve a
  ese punto cuando la página terminó de cargar, salvo que ya te hayas movido.
- Progreso local: al cambiar la posición se actualiza el ítem en memoria
  y se programa el guardado a 5 s (sin postergarlo mientras seguís leyendo); al volver o cerrar la aplicación se guarda
  de inmediato. La primera lectura también reporta progreso para registrar el
  historial.

### Recorte, filtros y avance automático

- `page_image.rs` busca los bordes lisos al decodificar, siempre: así `C` los
  recorta al instante. Recorta hasta un 25 % por lado y solo si el borde es casi
  blanco o casi negro. El recorte es una zona de textura (`uv`), no otra imagen,
  y `crops` lo recuerda aunque la página salga de la caché.
- Atenuado y cálido son un tinte al dibujar. Invertido cambia la luminosidad de
  los píxeles en el hilo que decodifica, así que cambiarlo recarga las páginas.
- `options.rs` tiene el avance automático y el menú de filtros, comunes a páginas
  y EPUB. En lectura continua baja `alto / auto_seconds` por segundo; en modo
  paginado espera `auto_seconds` y pasa. No avanza mientras falten páginas en
  pantalla y se detiene al final de la serie.
- Atajos: `A` avance automático, `,` y `.` más lento o más rápido, `C` recorte,
  `B` filtro, `M` continuo o paginado, `N` y `P` capítulo siguiente o anterior.
- egui limita un salto con el alto del frame anterior: si la tira acaba de
  crecer, `show_pages` lo repite en el frame siguiente.

### Modo paginado (manga)

El botón **Continuo/Paginado** del panel cambia el modo de la serie abierta,
local o remota. Se muestra un pliego por pantalla, sin zoom. Sin una elección
guardada, un manga local abre paginado, salvo que la página del medio sea más
de dos veces más alta que ancha (tiras).

- **Dirección:** derecha a izquierda por defecto; `←`/`→` y el clic en cada
  mitad de la pantalla siguen la dirección. `J`/`↓`/`Espacio`/`AvPág` siempre
  avanzan y `K`/`↑`/`RePág` siempre retroceden. `Inicio`/`Fin` van a la primera
  y última página del capítulo.
- **Páginas por pantalla:** un menú con «Una página», «Dos páginas» y «Dos
  páginas, portada sola»; las apaisadas van siempre solas. `O` alterna entre las
  dos vistas dobles; se recuerda por serie.
- **PDF:** si nunca se eligió otra cosa, abre en dos páginas con la portada sola
  y de izquierda a derecha (`AppSettings::pdf_reading_mode`).
- **Ajuste:** a lo alto (nunca desborda a lo ancho) o a lo ancho; en este caso
  la rueda y las teclas de avance desplazan la página y pasan al llegar al borde.
- Al pasar el final del capítulo se abre el siguiente; al retroceder desde la
  primera página, la última del anterior. El progreso guarda la última página
  visible del pliego.

### Capítulos remotos en el lector

- Al pulsar **Leer** en Explorar se pide `fetchChapterPages` (GraphQL, en un
  hilo del pool de Explorar). Las URLs devueltas se resuelven contra la base del
  servidor y se abren con `ReaderState::open_remote_with_zoom`, junto con la
  lista ordenada de capítulos (antiguo → reciente) y el capítulo inicial.
- **Lectura continua:** los capítulos cargados se aplanan en ítems
  `Page`/`Between`/`NextChapter`. Al acercarse al final del último capítulo
  cargado se pide el siguiente en segundo plano (`fetch_chapter_pages`, pool de
  2 hilos del lector) y se añade tras un separador sutil; el scroll no se mueve
  porque el layout ancla el ítem visible. Los botones **Anterior/Siguiente**
  saltan al primer ítem del capítulo adyacente (cargándolo si hace falta) y
  actualizan el progreso; los errores se muestran en el separador y con toast,
  y se reintentan con clic o con el botón.
- Cada capítulo cargado tiene claves de página propias en `PageCache` y su
  propio mapa de URLs. Como las dimensiones no se conocen hasta descargar cada
  imagen, el layout usa un aspecto provisional `1.4`. Tres hilos
  (`RemotePageLoader`) descargan con `get_absolute_bytes` + `decode_rgba` y
  envían el resultado por canal.
- La UI sube cada imagen a `PageCache` mediante `insert_page`. Si las
  dimensiones reales difieren del aspecto provisional, se recalcula el layout
  anclando el ítem/fracción que estaba arriba de la ventana. Mientras falta una
  página se dibuja «Cargando página N…»; si falla, una tarjeta con el error (no
  se reintenta automáticamente): la tarjeta tiene **Reintentar** y, con más de
  una fallida, **Reintentar las N que fallaron**.
- `ReaderOutcome.progress` incluye `chapter_id`, índice, nombre, página y total
  del capítulo activo. La app lo guarda en `library.json` (`remote_progress`)
  con título `"Serie — Capítulo"`, actualizando el historial automáticamente
  incluso desde el primer frame. Al reabrir un capítulo se restaura su
  `last_page` exacta. Explorar muestra Leído/Leyendo/página X/Y en los capítulos
  con progreso y permite filtrar solo no leídos.

## Integración con Suwayomi

### Protocolo

- Suwayomi actual eliminó la API REST JSON `/api/v1`; Koma usa **GraphQL** en
  `POST {base}/api/graphql` con JSON `{ "query", "variables" }`.
- Operaciones usadas: `aboutServer`, `sources`, `extensionStores`,
  `extensions`, `fetchExtensions`, `addExtensionStore`,
  `removeExtensionStore`, `updateExtension` (`install`/`update`/`uninstall`),
  `fetchSourceManga` (`SEARCH`/`POPULAR`/`LATEST`, `page` desde 1; la 0 devuelve vacío o repite la primera),
  `fetchMangaAndChapters` (`fetchManga`/`fetchChapters`) y
  `fetchChapterPages`.
- `Source` y `Extension` leen `contentWarning` (`SAFE`/`MIXED`/`NSFW`);
  `MIXED` y `NSFW` cuentan como contenido adulto. `MangaSummary` incluye
  `genre`, `status` y `sourceId` (escalar `Long`, aceptado como cadena o
  número) para el detalle y los bookmarks locales.
- Los escalares `Long` de Suwayomi (por ejemplo `sources.id`) viajan como
  cadenas JSON; `fetchSourceManga.input.source` se envía como cadena. Los `Int`
  (IDs de manga/capítulo) viajan como números.
- Las imágenes siguen siendo REST `GET`: miniaturas de manga, iconos de
  extensión y las URLs de páginas devueltas por `fetchChapterPages` (por
  ejemplo `/api/v1/manga/{id}/chapter/{index}/page/{n}`). Las rutas relativas
  se resuelven contra la base configurada conservando una subruta del servidor.
  `{index}` es el orden del capítulo y no su ID: `fetch_chapter_pages` agrega
  `#<chapter_id>` (no viaja por HTTP) para que la caché en disco no confunda
  capítulos si la fuente los reordena.
- Errores: `Network` (conexión/DNS/TLS/timeout), `Http` (HTTP no exitoso; 401
  indica que Basic Auth aún no está soportado), `GraphQl` (lista `errors`) y
  `Parse` (respuesta inesperada). Los mensajes de red son concisos y en español;
  de los de GraphQL se muestra la causa sin la traza de Java.

### Timeouts y límites

| Cliente | Conexión | Lectura/request | Uso |
| --- | --- | --- | --- |
| API GraphQL | 3 s | 15 s | catálogo, fuentes, capítulos, páginas |
| Tareas del servidor | 3 s | 180 s | instalar extensiones, releer o cambiar repositorios |
| Imágenes | 5 s | 60 s | portadas, iconos y páginas remotas |
| Descarga del JAR | 10 s | 60 s | descarga inicial de Suwayomi-Server |

`get_absolute_bytes` rechaza respuestas de más de 128 MiB y el lector rechaza
páginas de más de 256 MiB. Los timeouts son explícitos en
`repos/suwayomi.rs` y `repos/process.rs`, y están cubiertos por pruebas
(incluido un servidor que acepta la conexión y nunca responde).

### Hilos y coordinación

- `SuwayomiController` (compartido entre Repositorios y Explorar) tiene un
  `BgPool` de 3 hilos y aplica eventos por `poll(ctx)` una vez por frame.
  Usa `generation` + `epoch` para descartar respuestas viejas cuando cambia la
  configuración o se repite una operación. Al conectar (`aboutServer`) recarga
  catálogo y fuentes en paralelo; los repositorios se releen de internet una vez
  al día (o con el botón), y la fecha queda en `suwayomi/repos-leidos`. Las instalaciones usan otro pool de 2 hilos:
  al terminar se aplica el estado que devuelve `updateExtension` y se vuelven a
  pedir las listas locales, sin releer los repositorios. Si había una carga en
  curso se repite al terminar (`catalog_stale`). Un timeout al instalar no marca
  el servidor como desconectado, y un repositorio caído no oculta las
  extensiones conocidas: queda como aviso en `catalog_error`.
- `ExploreView` tiene un `BgPool` de 4 hilos para el catálogo y otro de 2 para
  detalle y capítulos, así abrir una serie no espera a una fuente lenta. Las
  epochs descartan respuestas viejas al cambiar de búsqueda, fuente o filtro, y
  los pedidos de catálogo viejos que seguían en cola no llegan a ejecutarse.
- Los hilos de cada `BgPool` se crean con su primer trabajo. Hay un solo cliente
  HTTP para la API y otro para imágenes, compartidos por todos.
- Con descargas en curso se consulta solo la cola, cada segundo; la lista de
  capítulos descargados se vuelve a pedir cuando algo sale de la cola.
- `KomaApp` mantiene una única `RemoteImageCache` compartida (320 texturas LRU,
  4 hilos, respaldo `cache/images/` de 96 MiB) para portadas de Explorar,
  **Siguiendo**, **Historial** e iconos de Extensiones. La clave de memoria
  incluye URL + tamaño + recorte (una portada de 480 px no reutiliza una
  textura de 140 px); la caché de disco guarda los bytes originales por URL.
  La cola tiene prioridad **Visible > Prefetch** (las grillas/listas prefetchean
  filas siguientes con prioridad baja y una petición visible la promueve) y
  `cancel_pending()` incrementa la época y vacía la cola al cambiar de
  pestaña, diseño, búsqueda, fuente, filtro, detalle o foco; los resultados en
  vuelo de la época anterior se descartan. Los fallos se reintentan a los 10 s
  en vez de quedar cacheados para siempre. `SuwayomiController::notice` se
  vacía con `take_notice()` para convertirse en toast contextual.
- El lector local decodifica páginas y abre el capítulo siguiente en un `BgPool`
  de 2 hilos, con 4 páginas en vuelo como máximo (las visibles primero). Al
  abrir un ítem, las dimensiones se siguen leyendo en el hilo de UI.
- Las páginas se suben con mipmaps para que se vean bien al reducirlas.
- `[profile.dev]` optimiza también `cargo run`: sin eso decodificar es unas 20
  veces más lento.
- Los hilos llaman a `ctx.request_repaint()` al terminar; la UI solo lee
  canales con `try_recv()`.

### Ciclo de vida del proceso Suwayomi local

El Java administrado arranca con topes de memoria (`-Xmx768m`, y devuelve al
sistema lo que no usa), sin la revisión periódica de su biblioteca, con
`MALLOC_ARENA_MAX=2` y prioridad baja. `suwayomi.log` se recorta al arrancar si
pasa 5 MB.

- Al abrir Koma (o al pulsar **Probar conexión** / **Reintentar conexión**),
  si `enabled = true`, `auto_start = true` y la URL es `http://127.0.0.1` o
  `http://localhost` sin subruta, el controlador ejecuta el arranque en un hilo
  del `BgPool`:
  1. Prueba `aboutServer`; si ya hay un Suwayomi respondiendo (externo o de
     otra instancia de Koma), se conecta sin lanzar ni apropiarse de nada. Si el
     puerto está ocupado por algo que no responde, no lanza otro (fallaría con la
     base de datos bloqueada): devuelve un error y, en Linux, nombra el PID que
     escucha y el comando para cerrarlo.
  2. Si `executable` está vacío, busca Java 21+ (`JAVA_HOME` o `java` en
     `PATH`) y, si no hay, descarga el JRE de Eclipse Temurin fijado en
     `JAVA_VERSION` a `<datos>/suwayomi/bin/jre-<versión>` (solo x86_64;
     verificado por SHA-256, descomprimido aparte con `tar` y renombrado al
     final). Después usa el JAR administrado
     `<datos>/suwayomi/bin/Suwayomi-Server.jar`. Si falta o está incompleto,
     descarga la versión fijada **v2.4.2373** desde el release oficial de
     GitHub con timeouts explícitos, límite de tamaño, archivo temporal
     `.download`, verificación SHA-256 y `rename` atómico. El progreso se
     informa a la UI (`Iniciando...` + porcentaje).
  3. Si `executable` apunta a un `.jar`, lo lanza con Java; si apunta a otro
     ejecutable, lo ejecuta tal cual. El JAR administrado (y los `.jar`
     personalizados) reciben flags de sistema para bindear solo en
     `127.0.0.1`, usar el puerto de la URL configurada, guardar datos en
     `<datos>/suwayomi`, y desactivar navegador inicial, bandeja del sistema,
     WebUI y KCEF (sin descargas extra de 243 MiB). Su `stdout`/`stderr` se
     agrega a `<datos>/suwayomi/suwayomi.log`.
  4. Espera hasta 90 s a que `aboutServer` responda, comprobando cada 350 ms si
     el proceso salió antes de tiempo. Si sale o vence el plazo, detiene el
     proceso y devuelve un error con el código de salida y las últimas líneas
     del log (o la ruta del log). Al conectar recarga catálogo y fuentes.
- **Parada:** `KomaApp::on_exit` llama a `SuwayomiController::shutdown()` y el
  `Drop` del controlador actúa como respaldo. Solo se detiene el proceso que
  lanzó Koma: en Unix se envía `SIGTERM`, se espera hasta 4 s y se escala a
  `SIGKILL`; en Windows se termina el proceso y se cierra el Job Object. En
  Linux el hijo además configura `PR_SET_PDEATHSIG=SIGTERM`, y en Windows se
  asigna a un Job Object con `KILL_ON_JOB_CLOSE`, de modo que si Koma muere de
  forma anormal (crash o `SIGKILL`) Suwayomi también termina. Un servidor
  externo detectado en el puerto nunca se mata.
- Cambiar la configuración guardada detiene el proceso administrado anterior
  en segundo plano y el siguiente sondeo arranca el que corresponda. Si
  `auto_start` está desactivado o la URL no es local, Koma solo sondea como
  cliente HTTP.

### Interfaz

La UI se apoya en `src/ui/`: paleta claro/oscuro y tema del sistema, Source Sans 3
y Literata dentro del binario (`assets/fonts/`), fuentes de respaldo del sistema (`DejaVuSans`, `NotoSansSymbols`, `NotoEmoji`, `seguisym`,
etc.) para evitar cuadritos, limpieza de emojis problemáticos, parser Markdown
ligero (encabezados, negritas, listas, enlaces y `<br>`), toasts contextuales y
widgets de portada 2:3. Los avisos de carga/acción se muestran como toast o
estado inline en su contexto, no como mensajes sueltos permanentes.

Todos los valores visuales salen de `src/ui/theme.rs`:

- **Glass:** `glass` es el tinte translúcido y `glass_edge` su borde superior.
  egui/glow no desenfoca lo que hay detrás. Las barras del lector usan
  `reader_bar(solid)`, que deja ver apenas la página
  con contraste verificado sobre blanco y negro y se puede volver opaca desde
  Ajustes (`reader_view.solid_bars`). Lo que flota sobre portadas o
  texto usa `glass_solid`, 92 % opaco.
- **Acentos:** `Palette::with_accent` cambia solo el color de acento. Un test
  exige contraste WCAG AA para los ocho en claro y oscuro.
- **Sombras y radios:** `shadows(lift)` da dos capas; los radios son constantes
  `RADIUS_*`.
- **Movimiento:** `MOTION` (160 ms) para pestañas, hover, portadas y avisos. Los
  skeletons son estáticos y nada pide repintado con la ventana quieta.

- **Asistente inicial:** aparece con `onboarding_done = false`; permite elegir
  Español/English, Claro/Oscuro/Sistema y el acento, aplicándolos al instante y
  persistiendo en `settings.json`. Se puede reabrir desde **Ajustes**.
- **Abrir detalle:** en Biblioteca, **Siguiendo** e **Historial**, solo el botón
  **Leer/Continuar** reanuda la lectura; pulsar la portada o el resto de la
  tarjeta o fila abre el detalle. Las series remotas usan el detalle de Explorar
  (con «Volver a Biblioteca»); los ítems locales, uno propio con portada,
  progreso y los demás de su carpeta.
- **Biblioteca:** título y búsqueda arriba; debajo las pestañas, «Elegir
  carpeta», el filtro de formato y el orden.
  Las acciones de cada tarjeta aparecen sobre la portada al pasar el mouse o
  con el foco del teclado, y con clic derecho. Pestañas **Biblioteca**
  (grilla virtualizada de portadas 2:3 locales), **Siguiendo** (series
  remotas en grilla con Abrir/Opciones, las que tienen novedades primero) e **Historial**. El historial agrupa los
  capítulos remotos por serie (una fila con el capítulo y página más recientes)
  y suma una fila por ítem local abierto; ordena por `updated_at`/`opened_at`,
  muestra portada 2:3 (la remota se deduce del ID de la serie, sin marcador),
  progreso y botones **Continuar/Leer** y **Quitar** por
  fila, más **Limpiar historial** con confirmación inline. Quitar una fila
  remota borra el progreso remoto de esa serie; quitarla local solo oculta el
  ítem del historial; ambos guardan `library.json` de inmediato (escritura
  atómica). El botón **Continuar** del historial remoto
  pide reanudar el capítulo exacto: Explorar muestra «Abriendo…» con
  **Cancelar**, salir de Explorar lo descarta y cerrar el lector vuelve a
  Biblioteca.
- **Explorar:** al entrar sin fuente seleccionada carga **Populares** agregados
  de hasta 6 fuentes activas ordenadas por idioma (UI primero, luego preferidos,
  luego `multi` e inglés), balanceando resultados por fuente y deduplicando.
  Suwayomi da una fuente por idioma: Koma muestra y consulta una sola por
  extensión y nombre, la del mejor idioma, así que lo que esa variante no
  tiene traducido no aparece. Con una fuente multiidioma elegida, un menú al
  lado cambia de idioma (vale hasta elegir otra fuente). Se muestran todos los
  resultados (la lista está virtualizada) y «Cargar más» pide la página
  siguiente solo a las fuentes que anunciaron tenerla; mientras llega, la
  grilla muestra tarjetas vacías al final. Si una fuente tarda más
  de 2 s se muestra lo que ya llegó, y si falla se la nombra con el motivo. La
  barra avisa cuántas fuentes oculta el filtro adulto o quedan fuera de las 6. Barra
  compacta con un desplegable de fuente (búsqueda rápida, contenido adulto y
  recarga adentro), búsqueda, Populares y Recientes (si la fuente lo soporta). La vista
  **Grilla** (por defecto) o **Lista** se persiste. La lista usa columnas
  acotadas (portada 48×72, información truncada y acciones apiladas dentro de
  una fila de 88 px) para evitar filas gigantes. El overlay de la grilla se
  pinta e interactúa con `Painter` + `Ui::interact` sin `Ui::put` ni
  asignaciones de layout, de modo que seguir una serie desde «Opciones» no cambia el tamaño de
  la tarjeta ni provoca saltos. El detalle
  va en dos columnas (portada y acciones a la izquierda) y muestra título, autor/artista, estado, fuente, 18+,
  descripción Markdown limpia, chips de géneros, «Seguir», selector de grupo (si hay más de uno), CTA principal, cantidad y último capítulo, y
  lista de capítulos con búsqueda, solo no leídos, orden recientes/antiguos,
  menú «Marcar» (leído, no leído, anteriores), indicadores Leído/Leyendo y barra de progreso. Si Suwayomi está desconectado
  muestra estado y acceso a **Ajustes → Fuentes**; los pedidos
  pendientes desde Biblioteca esperan mientras el servidor arranca.
- **Extensiones:** pestaña principal con búsqueda, filtro adulto, chips de
  idiomas preferidos (agregar/quitar) y tres secciones con contador:
  **Actualizaciones**, **Instaladas** y **Disponibles**. Al entrar se muestra
  Actualizaciones si hay pendientes o Instaladas si no las hay; al quedarse sin
  actualizaciones (por ejemplo tras **Actualizar todo**) salta directamente a
  Instaladas, y pulsar Actualizaciones con contador cero también salta allí.
  Instaladas ofrece Actualizar/Desinstalar; Disponibles se ordena por idioma de
  UI, luego preferidos (incluido `multi` si coincide con las preferencias),
  luego `multi`/`all` y finalmente por idioma/nombre. Una variante regional
  (`pt-BR`) cuenta como su idioma base. Suwayomi no expone descargas ni
  popularidad, así que no se ordena por eso. Instalar, actualizar,
  desinstalar y actualizar todo se ejecutan en el servidor y su resultado llega
  como toast. Si no hay conexión, ofrece un botón directo a Ajustes.
- **Ajustes** (`settings_view.rs`): pestañas Estilo (idioma, tema, acento,
  asistente), Lectura (zoom, pasos, filtro nocturno, barras, atajos),
  Biblioteca (carpetas, copia de seguridad, sincronización), Fuentes y
  Conexiones (AniList). Solo se dibuja la abierta.
- **Fuentes** (los repositorios se agregan pegando su URL): activar/desactivar Suwayomi,
  URL, inicio y parada automáticos, ruta opcional a JAR/ejecutable, Guardar,
  Probar conexión, badge/detalle de estado, botones **Iniciar servidor** y
  **Detener** para el proceso administrado por Koma (también disponible con
  inicio automático desactivado, y cancelable mientras está iniciando), tiendas
  del servidor (agregar/quitar `index.pb`/`.min.json`, actualizar catálogo) y
  URLs Koma locales v0.1 colapsables. Un servidor externo detectado se usa como
  cliente pero no se detiene.
- La biblioteca local no depende del estado de Suwayomi: se puede usar con la
  integración desactivada, con el servidor apagado o sin Suwayomi instalado.

### Descargas

Las descargas son de Suwayomi (cola, archivos en `rootDir/downloads`); Koma
solo envía órdenes (`enqueue`, `dequeue`, `deleteDownloaded`, `startDownloader`)
y lee en una sola consulta la cola y los capítulos en disco.
`explore/downloads.rs` la repite cada segundo mientras haya cola (cada 5 s si el
descargador está detenido).

Sin internet: `fetchChapterPages` funciona con capítulos descargados. Si
`fetchMangaAndChapters` falla, `manga_or_stored` usa lo que Suwayomi tiene en su
base y el detalle lo avisa. Las portadas que no estén en la caché de Koma quedan
con el marcador de posición: Suwayomi responde HTTP 500 sin red.

## Empaquetado

El workflow `descargas.yml` arma y prueba lo que se baja: `Koma.exe`,
`Koma-Linux.AppImage` y el instalador de Windows. Con una etiqueta `v*` los deja en
un borrador de release, junto con las licencias.

- **Windows, `Koma.exe`:** es lo que ofrecen el README y la landing. El programa
  suelto, sin instalar: anda desde cualquier carpeta y guarda todo en `%APPDATA%\Koma`.
  Como viaja solo, `LICENSE.txt` y `LICENCIAS.txt` van al lado en el release.
- **Windows, instalador:** para quien lo quiera en el menú Inicio. Se llama
  `Koma-Setup.exe` en el release y `Koma-Windows.exe` mientras se arma, y solo lo
  nombran las notas del release. Es `empaquetado/windows/koma.nsi` (NSIS, se arma en
  Linux). Instala en
  `%LOCALAPPDATA%\Programs\Koma` sin permisos de administrador. Al desinstalar
  borra `suwayomi/bin` (se vuelve a descargar) y deja lo demás de
  `%APPDATA%\Koma`. `koma.exe` lleva adentro las bibliotecas de Visual C++ y no abre
  consola; por eso los programas de consola se lanzan con `hide_console`.
  La firma se activa al configurar SignPath (ver [docs/firma.md](docs/firma.md)).
- **Linux:** `empaquetado/linux/armar.sh` compila en Debian 12 con la feature
  `empaquetado` (OpenSSL adentro) y suma un `bsdtar` mínimo para los `.cbr`.
  `AppRun` agrega Koma al menú y presta las bibliotecas de ventana y teclado que
  falten. `instalar.sh` descarga el AppImage a `~/.local/bin/koma`.
- **Publicar una versión:** subir `version` en `Cargo.toml`, hacer el commit, crear y
  subir la etiqueta (`git tag v0.3.0 && git push origin v0.3.0`), revisar el borrador
  y publicarlo. No marcarlo como «pre-release»: los enlaces `releases/latest` lo
  saltean.

## Configurar Suwayomi

1. Por defecto Koma arranca y detiene su propio Suwayomi local. La primera vez
   descarga el JAR oficial v2.4.2373 (~175 MiB) en el directorio de datos de
   Koma, verificando su SHA-256. Si el sistema no
   tiene Java 21 o superior, descarga también el suyo (~50 MB).
   Tras 20 minutos sin uso, Koma cierra el proceso propio y conserva lo ya
   cargado. Cuentan como uso Explorar, Extensiones, Ajustes → Fuentes, la
   pestaña Descargas, un capítulo en línea abierto y el trabajo en curso; los
   cuatro primeros y «Buscar novedades» lo vuelven a arrancar, la revisión
   automática no.
2. Si ya hay un Suwayomi corriendo en `http://127.0.0.1:4567`, Koma lo detecta
   y lo usa sin lanzar otro ni cerrarlo al salir. También se puede indicar un
   JAR o ejecutable propio en **Ajustes → Fuentes → Avanzado**, o
   desactivar el inicio automático y usar **Iniciar servidor**/**Detener** a
   mano.
3. En **Ajustes → Fuentes**, pegar la URL de un repositorio de extensiones, o
   actualizar el catálogo si ya está. Koma no trae ni recomienda ninguno. El
   inicio automático (paso 1) solo corre cuando hay uno cargado
   (`suwayomi/hay-repositorio`); sin ninguno, **Iniciar Suwayomi** lo arranca a
   mano.
4. Abrir la pestaña **Extensiones**, instalar las deseadas y pasar a
   **Explorar** para buscar y leer.
5. Al cerrar Koma, el Suwayomi lanzado por Koma recibe `SIGTERM`/se termina y
   libera el puerto. El log queda en `<datos>/suwayomi/suwayomi.log`.
6. Si se usa autenticación básica en Suwayomi, Koma v0.2 mostrará el error HTTP
   401; desactivarla en el servidor o esperar soporte futuro.

## Verificación

```bash
cargo fmt --check
cargo check
cargo clippy --all-targets
cargo test
cargo build
cargo check --target x86_64-pc-windows-gnu
```

Las pruebas unitarias cubren EPUB (metadatos, índice, bloques, progreso), OPDS
(feeds, búsqueda y descarga, con archivos de `src/repos/fixtures/`), modelos, bookmarks, agrupación/borrado/limpieza
del historial, deduplicación de `remote_progress` y migración de
`library.json`; `settings.json`, preferencias y cuantización del zoom; escaneo
local; portadas 2:3 y caché de portadas locales en disco; `DiskCache` (LRU,
límites, claves hash); contraste de los acentos en claro y oscuro; `RemoteImageCache` (recorte, disco, prioridad
visible/prefetch, promoción y cancelación por época); Markdown/limpieza de
emojis; lector local y remoto (zoom de ancho fijo, rueda, una sola aplicación del zoom
en HiDPI, anclaje de `Ctrl + rueda`, prioridad/cancelación de páginas, lectura
de páginas desde disco sin red, capítulo siguiente con separador y progreso
exacto por capítulo, recorte, filtro invertido, avance automático y atajos); Explorar (numeración de páginas, resultados parciales,
pedidos viejos en cola, agregación balanceada, layout compacto de lista y clic del overlay sin alterar el layout); secciones e idiomas
preferidos de Extensiones; ciclo de instalación con un repositorio caído o un
timeout; copia del JSON dañado; normalización/migración de `repos.json`;
validación de URLs; parsing/errores GraphQL; envío de IDs `Long` como cadena;
timeouts explícitos; un servidor que no responde; descarga verificada por
SHA-256 con archivo temporal; detección de Java; flags headless del comando de
Suwayomi; terminación del proceso hijo al soltarlo; y validación de
inicio/parada manual del servidor.

## Resaltador, historial de navegación y ventana

- **Resaltador:** `library.json` guarda `highlights`, un mapa del id del título
  local (o `remote:<servidor>:chapter:<id>`) a sus trazos: página, color,
  opacidad, grosor, proporción de la página y puntos en diezmilésimas. No
  dependen del zoom ni del recorte. Si la proporción de una página cambia más de
  3 %, sus trazos no se dibujan (quedan guardados). Viajan en la copia de
  seguridad; no en la sincronización por carpeta. En EPUB el
  texto se reacomoda, así que se guarda aparte, en `text_highlights`: capítulo,
  bloque y letra inicial y final. Si el bloque cambió de largo, el tramo no se
  dibuja.
- **Atrás y Adelante:** `KomaApp` observa en cada frame dónde está (vista,
  pestaña, detalle y lectura) y `core/history.rs` lo apila. Cambiar de capítulo
  dentro de una lectura no suma una entrada.
- **Ventana:** se abre sin decoración; `ui/window.rs` pone los botones, el
  arrastre desde la franja superior y el cambio de tamaño por los bordes. Minimizar
  depende del compositor.
