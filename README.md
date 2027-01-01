# Koma

![Koma: free and made in Rust](docs/gifs/00-portada.gif)

A desktop reader for manga, manhwa, novels and textbooks (EPUB and PDF), written in Rust. Linux and Windows.

[Leer en español](#español)

## Status

Version 0.2.0, in development. There are no published releases or binaries yet: you build it from source. It is used daily on Linux. On Windows it is compiled and tested automatically, but nobody has used it there yet, so expect problems.

Koma is made with the help of Claude, Anthropic's AI, through Claude Code.

## A look

These are animated recreations of the interface, not screen recordings; covers and art are made up.

**Library, with «Continue reading»**

![Library, with «Continue reading»](docs/gifs/01-biblioteca.gif)

**Continuous reading: a manhwa strip that scrolls into the next chapter**

![Continuous reading: a manhwa strip that scrolls into the next chapter](docs/gifs/02-lectura-continua.gif)

**Manga in two pages, right to left**

![Manga in two pages, right to left](docs/gifs/03-dos-paginas.gif)

**Reader filters and backgrounds**

![Reader filters and backgrounds](docs/gifs/04-filtros.gif)

**Highlighter on EPUB text and on comic panels**

![Highlighter on EPUB text and on comic panels](docs/gifs/05-resaltador.gif)

**The eight accent colors**

![The eight accent colors](docs/gifs/06-acentos.gif)

## Features

**Local library (no internet, no server)**
- Reads image folders (JPG, PNG, WebP), `.cbz` and `.cbr` files, EPUB and PDF.
- Single files with «Open file», from the command line (`koma volume.cbz`) or by dropping them on the window (not on Wayland yet).
- Reads `ComicInfo.xml` (in `.cbz`, `.cbr` or folders): title, number, author and whether it is manga or webtoon.
- EPUB with table of contents and adjustable type (sans, serif or mono, size, line spacing and line width); it remembers exactly where you stopped.
- PDF with page field and table of contents.
- Title search, sorting and your own categories.
- History and saved progress.
- Backup and restore in a single file.

**Reader**
- Continuous (webtoon) reading that chains the next chapter.
- Paged mode for manga: right to left, one page, two pages, or two pages with the cover alone (`O` switches between those two), fit height or width. PDFs open in two pages with the cover alone, left to right.
- Each local series opens in its own mode (manga paged, long strips continuous) and remembers the one you pick.
- Reopening in continuous mode returns to the same height inside the page.
- Controls stay out of the way while you read (`H` pins them): move the mouse to the top for the back and chapter bar, or to the bottom for a panel with the page strip, an editable page number, reading mode, zoom, highlighter, filters, bookmarks and contents.
- Crops blank page borders, per series.
- Default, black, gray or sepia background.
- Night filters: dim, warm or inverted (artwork keeps its hues).
- Automatic scrolling, 2 to 60 seconds per screen; also for EPUB.
- Zoom, fullscreen and configurable scroll speed.
- AniList: connect it in **Settings** (create a client with the Redirect URL `http://127.0.0.1:7823/callback`, enter its Client ID and authorize in the browser; the Client Secret is not used), Suwayomi series link by themselves when there is no doubt which work it is (otherwise Koma asks, with covers; you can also paste the AniList link), and Koma records the last chapter you read on your list, sending it later if you are offline. It never lowers what is already there.
- Progress and bookmarks sync between computers through a shared folder (Syncthing, Dropbox…), chosen in **Settings**. Each comic is matched by its name and its parent folder's name; PDFs and EPUBs by file name alone.
- Bookmarks with notes in your library's books and comics (`D` bookmarks, `L` opens the list).
- Highlighter for comics and PDFs: the **Highlight** button in the reader, four colors, three widths, opacity, eraser, and clear by page or chapter. A nearly horizontal stroke is straightened. Saved in your library.
- In EPUBs the same button highlights the text you drag over; the mark stays put when you change the font. Eraser and clear by chapter.
- Night filters with 0–100 % strength, and slightly translucent reader bars (or opaque, from Settings).
- One Library tab with Books and Manhwa/Manga sections and a quick filter. Series you read through Suwayomi show up on their own, with the latest chapter and progress.
- Back and Forward through views and reading (`Alt + ←` / `Alt + →`, or the mouse side buttons).
- Keyboard shortcuts for all of the above: `?` opens the help, where you can change them (also from Settings).

**Books online (OPDS catalogs, no Suwayomi needed)**
- Browse and search catalogs such as Project Gutenberg, textos.info, the Internet Archive or your own Calibre.
- See cover, author, language and summary, and download the EPUB or PDF straight into your library.

**Online, through [Suwayomi](https://github.com/Suwayomi/Suwayomi-Server)**
- Browse and search the sources of the extensions you install, and switch the language of multi-language ones.
- Retry a page that failed to load, or all of them at once.
- Follow series and see how many new chapters they have.
- Pick a scanlation group (one version per chapter) and mark chapters as read.
- Download chapters to read offline.
- Manage extensions. Koma can download, start and stop the server for you.

**Interface:** Spanish or English, light, dark or system theme, eight accent colors. The fonts (Literata and Source Sans 3, SIL OFL license, in `assets/fonts/`) are built into the program.

## Compared with other software

| | Koma | Mihon | Kavita | Suwayomi-Server |
|---|---|---|---|---|
| What it is | Desktop app | Android app | Self-hosted reading server | Server compatible with Mihon extensions |
| How you read | Native window, no browser | On a phone or tablet | Browser or other apps | Browser or other clients |
| Local books without a server | Yes | Yes | No, needs its server | No, needs its server |

Koma's strengths: it is native (no WebView or JavaScript), reads your files without setting up a server, and puts EPUB and PDF books, local manga, OPDS catalogs and Suwayomi sources in one window.

What it does **not** have yet and others do: MyAnimeList sync (Mihon), multiple users (Kavita), an Android or web version. PDFs have no search, text copy or password support. EPUBs ignore the book's own styles, links can't be clicked and DRM-protected books don't open. OPDS catalogs that need a login don't work yet, and Internet Archive loans and audiobooks can't be opened.

## Build and run

You need a recent stable [Rust](https://rustup.rs) (1.95 or newer; developed with 1.100) and Git.

### Linux

Four steps. The first build takes a few minutes.

**1. Install the packages** for your distribution (compiler, OpenSSL, the portal for file dialogs and `bsdtar` for `.cbr` files).

Arch, CachyOS, EndeavourOS, Manjaro:

```bash
sudo pacman -S --needed base-devel git curl openssl libarchive xdg-desktop-portal xdg-desktop-portal-gtk
```

Debian, Ubuntu, Linux Mint, Pop!_OS:

```bash
sudo apt update && sudo apt install build-essential pkg-config git curl libssl-dev libarchive-tools xdg-desktop-portal xdg-desktop-portal-gtk
```

Fedora:

```bash
sudo dnf install gcc pkgconf-pkg-config git curl openssl-devel bsdtar xdg-desktop-portal xdg-desktop-portal-gtk
```

openSUSE (Tumbleweed, Leap):

```bash
sudo zypper install gcc pkgconf-pkg-config git curl libopenssl-devel bsdtar xdg-desktop-portal xdg-desktop-portal-gtk
```

If your desktop already ships its own portal (GNOME, KDE), you don't need the GTK one.

**2. Install Rust** with [rustup](https://rustup.rs) (the version your distribution packages may be too old), accept the default option and then open a new terminal:

```bash
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
```

**3. Download and install Koma:**

```bash
git clone https://github.com/Quiettdesu/Koma.git && cd Koma && cargo install --path . --locked
```

**4. Run it:**

```bash
koma
```

To update, from the `Koma` folder:

```bash
git pull && cargo install --path . --locked
```

To uninstall: `cargo uninstall koma`. It does not add an entry to the application menu yet.

#### Java, only for online series

Local books, comics and OPDS catalogs need nothing else. Reading series online goes through Suwayomi, which needs **Java 21 or newer**:

| Distribution | Command |
|---|---|
| Arch | `sudo pacman -S jre21-openjdk` |
| Debian 13, Ubuntu 24.04 or newer | `sudo apt install openjdk-21-jre` |
| Fedora | `sudo dnf install java-latest-openjdk` |
| openSUSE | `sudo zypper install java-21-openjdk` |

Debian 12 has no Java 21 in its repositories: install [Temurin](https://adoptium.net) 21 or newer if you want to read online.

### Windows

1. Install [Git](https://git-scm.com/download/win).
2. Install Rust with [rustup](https://rustup.rs) and accept the default MSVC toolchain. When it offers to install the Visual Studio Build Tools, accept, with the «Desktop development with C++» workload.

You don't need OpenSSL, and Windows 10 and later already ship `bsdtar`. To read online, install Java 21 or newer from [Temurin](https://adoptium.net). Then:

```bash
git clone https://github.com/Quiettdesu/Koma.git
```

```bash
cd Koma
```

```bash
cargo run --release
```

The first build takes a few minutes.

## First launch

On first launch Koma walks you through language, theme, accent, reading folder and, if you want, an extension repository: Koma ships none, you paste the address of the one you use.

Suwayomi starts with the app only once a repository is loaded and, after 20 minutes with no Explore, online chapters or downloads, Koma closes the one it launched (never an external server) and starts it again when you open Explore. If a `suwayomi/` folder next to the executable holds `Suwayomi-Server.jar` and, optionally, a Java runtime in `jre/`, Koma uses those; otherwise you need Java 21 or newer and Koma downloads Suwayomi-Server on first use (about 175 MiB). Repositories can also be changed in Settings; see [ARCHITECTURE.md](ARCHITECTURE.md#configurar-suwayomi) (in Spanish).

Koma does not include or host any content.

## Modifying it

```text
src/
├── main.rs      startup and window
├── app.rs       navigation and Library (Settings: settings_view.rs)
├── onboarding/  the first-launch welcome
├── core/        models, library, storage, PDF, search and backup
├── reader/      the reader (continuous and paged) and EPUB books
├── explore/     Explore (manga and books), series pages, updates and downloads
├── repos/       Suwayomi (client, process and extensions) and OPDS catalogs
└── ui/          colors, fonts, side menu and interface pieces
```

- Every interface string has both languages: `lang.pick("español", "english")`.
- The UI thread never waits for the network or slow disk work; that runs on other threads.
- Before a change: `cargo fmt --check && cargo clippy --all-targets && cargo test`.
- Code comments, commit messages and [ARCHITECTURE.md](ARCHITECTURE.md) are in Spanish.
- How to take part: [CONTRIBUTING.md](CONTRIBUTING.md). Security problems: [SECURITY.md](SECURITY.md).

## License

Koma is free software under the [GPL-3.0](LICENSE) (version 3 only): you may use, modify and share it, and whoever distributes a modified version has to share its source. Copyright © 2026 Quiettdesu.

The fonts in `assets/fonts/` have their own license (SIL OFL), included in that folder.

---

<a id="español"></a>

# Koma (en español)

Lector de escritorio para manga, manhwa, novelas y libros de texto (EPUB y PDF), escrito en Rust. Linux y Windows.

## Estado

Versión 0.2.0, en desarrollo. Todavía no hay versiones publicadas ni ejecutables: se compila desde el código. En Linux se usa a diario. En Windows se compila y se prueba automáticamente, pero todavía nadie lo usó ahí, así que puede haber problemas.

Koma está hecho con la ayuda de Claude, la IA de Anthropic, mediante Claude Code.

Las animaciones de la interfaz están arriba, en [A look](#a-look): son recreaciones, no grabaciones, con portadas y dibujos inventados.

## Qué hace

**Biblioteca local (sin internet ni servidor)**
- Lee carpetas de imágenes (JPG, PNG, WebP), archivos `.cbz` y `.cbr`, EPUB y PDF.
- Archivos sueltos con «Abrir archivo», por línea de comandos (`koma tomo.cbz`) o arrastrándolos a la ventana (en Wayland todavía no).
- Lee `ComicInfo.xml` (en `.cbz`, `.cbr` o carpetas): título, número, autor y si es manga o webtoon.
- EPUB con índice y letra a elección (sans, serif o fija, tamaño, interlineado y ancho de línea); recuerda el punto exacto donde quedaste.
- PDF con campo «Página» e índice.
- Búsqueda por título, orden y categorías propias.
- Historial y progreso guardado.
- Copia de seguridad y restauración en un solo archivo.

**Lector**
- Lectura continua (webtoon) que encadena el capítulo siguiente.
- Modo paginado para manga: derecha a izquierda, una página, dos páginas o dos páginas con la portada sola (con `O` se alterna entre estas dos), ajuste a lo alto o a lo ancho. Los PDF abren en dos páginas con la portada sola, de izquierda a derecha.
- Cada serie local abre sola en su modo (un manga, paginado; las tiras largas, continuo) y recuerda el que elijas.
- Al reabrir, la lectura continua vuelve a la misma altura dentro de la página.
- Controles ocultos mientras leés (`H` los deja fijos): al llevar el mouse arriba aparece la barra para volver y cambiar de capítulo; abajo, un panel con la tira de páginas, el número de página editable, el modo de lectura, el zoom, el resaltador, los filtros, los marcadores y el índice.
- Recorte de bordes lisos, por serie.
- Fondo normal, negro, gris o sepia.
- Filtros nocturnos: atenuado, cálido o invertido (los dibujos conservan su tono).
- Avance automático, de 2 a 60 segundos por pantalla; también en EPUB.
- Zoom, pantalla completa y velocidad de scroll configurable.
- AniList: se conecta en **Ajustes** (creás un cliente con la Redirect URL `http://127.0.0.1:7823/callback`, ponés su Client ID y autorizás en el navegador; el Client Secret no se usa), las series de Suwayomi se vinculan solas cuando no hay duda de qué obra es (si la hay, Koma pregunta con portadas; también se puede pegar el enlace de AniList) y Koma anota en tu lista el último capítulo leído; sin conexión, lo manda al volver. Nunca baja lo que ya figura allí.
- Sincronización del progreso y los marcadores entre computadoras con una carpeta compartida (Syncthing, Dropbox…): se elige en **Ajustes**. Cada cómic se reconoce por su nombre y el de su carpeta contenedora; los PDF y EPUB, con el nombre alcanza.
- Marcadores con nota en los libros y cómics de la biblioteca (`D` marca, `L` abre la lista).
- Resaltador sobre cómics y PDF: botón **Resaltar** en el lector, cuatro colores, tres grosores, opacidad, borrador y limpieza por página o capítulo. Un trazo casi horizontal queda recto. Se guarda en tu biblioteca.
- En los EPUB el mismo botón resalta el texto que arrastrás; la marca sigue en su lugar aunque cambies la letra. Borrador y limpieza por capítulo.
- Filtros nocturnos con intensidad de 0 a 100 %, y barras del lector apenas translúcidas (u opacas, en Ajustes).
- Biblioteca en una sola pestaña, con secciones de Libros y de Manhwa/Manga y filtro rápido. Las series que leés en Suwayomi aparecen solas, con su último capítulo y progreso.
- Atrás y Adelante entre vistas y lecturas (`Alt + ←` / `Alt + →`, o los botones laterales del mouse).
- Atajos de teclado para todo lo anterior: `?` abre la ayuda, y ahí mismo se cambian (también desde Ajustes).

**Libros en línea (catálogos OPDS, sin Suwayomi)**
- Recorrer y buscar en catálogos como Project Gutenberg, textos.info, Internet Archive o el de tu propio Calibre.
- Ver portada, autor, idioma y resumen, y descargar el EPUB o PDF directo a tu biblioteca.

**En línea, con [Suwayomi](https://github.com/Suwayomi/Suwayomi-Server)**
- Explorar y buscar en las fuentes de las extensiones que instales, y cambiar el idioma de las que tienen varios.
- Reintentar una página que no cargó, o todas a la vez.
- Seguir series y ver cuántos capítulos nuevos tienen.
- Elegir grupo de traducción (una sola versión de cada capítulo) y marcar leídos.
- Descargar capítulos para leerlos sin internet.
- Administrar extensiones. Koma puede descargar, iniciar y detener el servidor solo.

**Interfaz:** español o inglés, tema claro, oscuro o del sistema, ocho colores de acento. Las fuentes (Literata y Source Sans 3, licencia SIL OFL, en `assets/fonts/`) van dentro del programa.

## Frente a otros programas

| | Koma | Mihon | Kavita | Suwayomi-Server |
|---|---|---|---|---|
| Qué es | Aplicación de escritorio | Aplicación para Android | Servidor de lectura propio | Servidor compatible con extensiones de Mihon |
| Cómo se lee | Ventana nativa, sin navegador | En el teléfono o tablet | Navegador u otras apps | Navegador u otros clientes |
| Libros locales sin servidor | Sí | Sí | No, necesita su servidor | No, necesita su servidor |

Las ventajas de Koma: es nativo (sin WebView ni JavaScript), lee tus archivos sin montar un servidor y junta en una ventana los libros EPUB y PDF, el manga local, los catálogos OPDS y las fuentes de Suwayomi.

Lo que todavía **no** tiene y otros sí: sincronización con MyAnimeList (Mihon), varios usuarios (Kavita), versión para Android o web. En PDF no hay búsqueda, copia de texto ni apertura con contraseña. En EPUB no se aplican los estilos propios del libro, los enlaces no se pueden tocar y no abre libros con DRM. Los catálogos OPDS con usuario y contraseña todavía no funcionan, y los préstamos y audiolibros de Internet Archive no se pueden abrir.

## Instalar y ejecutar

Necesitás [Rust](https://rustup.rs) estable reciente (1.95 o superior; se desarrolla con 1.100) y Git.

### Linux

Son cuatro pasos. La primera compilación tarda unos minutos.

**1. Instalá los paquetes** de tu distribución (compilador, OpenSSL, el portal para elegir archivos y `bsdtar` para los `.cbr`).

Arch, CachyOS, EndeavourOS, Manjaro:

```bash
sudo pacman -S --needed base-devel git curl openssl libarchive xdg-desktop-portal xdg-desktop-portal-gtk
```

Debian, Ubuntu, Linux Mint, Pop!_OS:

```bash
sudo apt update && sudo apt install build-essential pkg-config git curl libssl-dev libarchive-tools xdg-desktop-portal xdg-desktop-portal-gtk
```

Fedora:

```bash
sudo dnf install gcc pkgconf-pkg-config git curl openssl-devel bsdtar xdg-desktop-portal xdg-desktop-portal-gtk
```

openSUSE (Tumbleweed, Leap):

```bash
sudo zypper install gcc pkgconf-pkg-config git curl libopenssl-devel bsdtar xdg-desktop-portal xdg-desktop-portal-gtk
```

Si tu escritorio ya trae su propio portal (GNOME, KDE), el de GTK no hace falta.

**2. Instalá Rust** con [rustup](https://rustup.rs) (el que trae tu distribución puede ser viejo), aceptá la opción por defecto y después abrí una terminal nueva:

```bash
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
```

**3. Descargá e instalá Koma:**

```bash
git clone https://github.com/Quiettdesu/Koma.git && cd Koma && cargo install --path . --locked
```

**4. Abrilo:**

```bash
koma
```

Para actualizar, desde la carpeta `Koma`:

```bash
git pull && cargo install --path . --locked
```

Para desinstalar: `cargo uninstall koma`. Todavía no agrega un acceso en el menú de aplicaciones.

#### Java, solo para leer en línea

Los libros y cómics locales y los catálogos OPDS no necesitan nada más. Las series en línea pasan por Suwayomi, que pide **Java 21 o superior**:

| Distribución | Comando |
|---|---|
| Arch | `sudo pacman -S jre21-openjdk` |
| Debian 13, Ubuntu 24.04 o más nuevo | `sudo apt install openjdk-21-jre` |
| Fedora | `sudo dnf install java-latest-openjdk` |
| openSUSE | `sudo zypper install java-21-openjdk` |

Debian 12 no tiene Java 21 en sus repositorios: si querés leer en línea, instalá [Temurin](https://adoptium.net) 21 o superior.

### Windows

1. Instalá [Git](https://git-scm.com/download/win).
2. Instalá Rust con [rustup](https://rustup.rs) y dejá la opción por defecto (MSVC). Cuando ofrezca instalar las Visual Studio Build Tools, aceptá, con la carga «Desarrollo para el escritorio con C++».

OpenSSL no hace falta, y Windows 10 o más ya trae `bsdtar`. Para leer en línea, instalá Java 21 o superior desde [Temurin](https://adoptium.net). Después:

```bash
git clone https://github.com/Quiettdesu/Koma.git
```

```bash
cd Koma
```

```bash
cargo run --release
```

La primera compilación tarda unos minutos.

## Primera apertura

La primera vez, Koma muestra una bienvenida para elegir idioma, tema, acento, carpeta y, si querés, un repositorio de extensiones: Koma no trae ninguno, pegás la dirección del que uses.

Suwayomi arranca con la app solo cuando hay un repositorio cargado y, si pasan 20 minutos sin Explorar, capítulos en línea ni descargas, Koma cierra el que lanzó (nunca un servidor externo) y lo vuelve a arrancar al entrar a Explorar. Si junto al ejecutable hay una carpeta `suwayomi/` con `Suwayomi-Server.jar` y, opcionalmente, un Java en `jre/`, Koma usa esos; si no, hace falta Java 21 o superior y la primera vez descarga Suwayomi-Server (unos 175 MiB). Los repositorios también se cambian desde Ajustes; los detalles están en [ARCHITECTURE.md](ARCHITECTURE.md#configurar-suwayomi).

Koma no incluye ni aloja contenido.

## Si querés modificarlo

```text
src/
├── main.rs      arranque y ventana
├── app.rs       navegación y Biblioteca (Ajustes: settings_view.rs)
├── onboarding/  la bienvenida de la primera apertura
├── core/        modelos, biblioteca, guardado, PDF, búsqueda y copia de seguridad
├── reader/      el lector (continuo y paginado) y los libros EPUB
├── explore/     Explorar (manga y libros), detalle de series, novedades y descargas
├── repos/       Suwayomi (cliente, proceso y extensiones) y catálogos OPDS
└── ui/          colores, fuentes, menú lateral y piezas de interfaz
```

- Los textos de la interfaz van en los dos idiomas: `lang.pick("español", "english")`.
- El hilo de la interfaz nunca espera a la red ni al disco lento: eso va en hilos aparte.
- Antes de un cambio:

```bash
cargo fmt --check && cargo clippy --all-targets && cargo test
```

El diseño completo está en [ARCHITECTURE.md](ARCHITECTURE.md). Cómo colaborar: [CONTRIBUTING.md](CONTRIBUTING.md#cómo-colaborar). Problemas de seguridad: [SECURITY.md](SECURITY.md#seguridad).

## Licencia

Koma es software libre bajo [GPL-3.0](LICENSE) (solo la versión 3): podés usarlo, modificarlo y repartirlo, y quien reparta una versión modificada tiene que mostrar su código. Copyright © 2026 Quiettdesu.

Las fuentes de letra de `assets/fonts/` tienen su propia licencia (SIL OFL), incluida en esa carpeta.
