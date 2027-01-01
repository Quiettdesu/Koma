// Todos los textos que cambian de idioma. El inglés de los data-t está en index.html.
const ES = {
  skip: 'Ir a los pasos de instalación',
  navInstall: 'Instalar',
  h1: 'Tus mangas y tus libros en una sola ventana',
  sub: 'Koma es un lector de escritorio libre y gratuito, hecho en Rust, para Linux y Windows.',
  ctaInstall: 'Instalar Koma',
  ctaCode: 'Ver el código',
  note: 'En el manga, un <em>koma</em> es una viñeta. Esta página tiene seis y se lee como un manga: de derecha a izquierda.',
  h_library: 'Todo lo que leés, en un mismo estante',
  p_library: 'Elegí una carpeta. Koma encuentra los EPUB, PDF, CBZ, CBR y las imágenes sueltas, y recuerda dónde quedaste en cada uno.',
  uiLibrary: 'Biblioteca', uiExplore: 'Explorar', uiSettings: 'Ajustes', uiKeep: 'Seguir leyendo',
  h_strip: 'Seguí bajando',
  p_strip: 'El manhwa se lee como una sola tira, y el capítulo siguiente ya te espera al final de este.',
  h_pages: 'Dos páginas, de derecha a izquierda',
  p_pages: 'El manga se abre como fue pensado: de derecha a izquierda, de a una página o de a dos, y con la portada sola si querés.',
  h_marks: 'Marcá lo que importa',
  p_marks: 'Resaltá novelas, apuntes y hasta viñetas, en cuatro colores. Probalo: arrastrá sobre el texto.',
  h_night: 'Bajale la luz',
  p_night: 'Tres filtros para leer de noche, con la intensidad que quieras. El invertido pone el papel negro y respeta el color de los dibujos.',
  strength: 'Intensidad',
  h_accent: 'Hacela tuya',
  p_accent: 'Ocho acentos, en claro u oscuro. Elegí uno y esta página también cambia.',
  h_install: 'Instalar Koma',
  p_install: 'La descargás y la abrís. Actualizarla es hacer lo mismo otra vez: tu biblioteca queda.',
  h_has: 'También trae',
  h_not: 'Todavía no tiene',
  h_join: 'Abierta a cambios',
  p_join: 'Koma es GPL-3.0: podés usarla, modificarla y compartirla, siempre que tu versión también quede abierta. Hay tareas elegidas para una primera colaboración.',
  ctaIssues: 'Ver las tareas abiertas',
  ctaGuide: 'Leer la guía para colaborar',
  foot1: 'Koma no incluye ni aloja contenido. Las series en línea pasan por Suwayomi, con las extensiones que agregues.',
  foot2: 'La interfaz de esta página es una recreación, y sus portadas y dibujos son inventados. Koma está hecha con la ayuda de Claude, la IA de Anthropic.',
};

const UI = {
  en: {
    title: 'Koma: manga and books in one window',
    chapter: 'Chapter', go: 'Continue', copy: 'Copy', copied: 'Copied', copyFail: 'The browser didn’t let us copy it. It’s already selected: press Ctrl+C.', pen: 'Highlight in', erase: 'Clear',
    penNames: ['yellow', 'green', 'blue', 'pink'],
    filters: ['None', 'Dim', 'Warm', 'Inverted'],
    accents: ['Amber', 'Orange', 'Sand', 'Indigo', 'Blue', 'Teal', 'Green', 'Pink'],
    scenes: ['Start', 'Library', 'Long strips', 'Two pages', 'Highlighter', 'Night filters', 'Accents'],
    mapLabel: 'Panels of this page',
    book: ['The green table', [
      'The first night I climbed to the lighthouse, the wind beat on the windows as if it wanted to come in. On the table I found a notebook with green covers, swollen with damp, and a lamp that still held oil.',
      'Whoever kept this light before me *1wrote everything down: the hour of the tide, the ships that passed*, the color of the sky before each storm.',
      '*2“The sea never warns you twice,”* said the first page. Below it, a list of names crossed out one by one, all but the last.',
      'I learned the trade from those notes. One afternoon in April the notebook stopped talking about ships. The pages that followed described *3a light that answered from the horizon*, where there was no island and no harbor.',
    ]],
    has: ['Bookmarks with notes', 'Auto-scroll, from 2 to 60 seconds per screen', 'Blank page borders cropped, series by series', 'Free book catalogs (OPDS), such as Project Gutenberg or your own Calibre', 'Progress shared between computers through a synced folder', 'Backup and restore in a single file', 'Shortcuts for everything, and you can change them', 'English and Spanish'],
    not: ['Search and text copy in PDFs', 'Clickable links inside EPUBs', 'Books with DRM', 'OPDS catalogs that ask for a password', 'A phone or web version'],
    steps: {
      win: 'Koma.exe', winGet: 'Download it and open it', winNote: 'There is nothing to install: that file is the whole program. Keep it wherever you like. For Windows 10 or 11, 64-bit.',
      warn: 'If Windows warns you', warnNote: 'If it says «Windows protected your PC», choose <b>More info</b> and then <b>Run anyway</b>. It says that about programs it doesn’t know yet, and Koma has no paid signature.',
      shell: 'Or install it without that warning', shellNote: 'Open PowerShell from the Start menu and paste this. It doesn’t ask for an administrator password, and Koma appears in the Start menu.',
      winWarn: 'Koma passes its tests on Windows, but few people have used it there yet. If you try it, tell us how it went in an issue.',
      line: 'Paste this into a terminal', lineNote: 'It doesn’t ask for your password, and Koma appears in your application menu.',
      linux: 'Koma-Linux.AppImage', hand: 'Or without a terminal', handNote: 'Download this file, allow it to run as a program in its properties and open it. For 64-bit PCs with a distribution from 2022 or newer.',
      java: 'To read series online you don’t install anything else: the first time, Koma downloads what it needs, up to 240 MB.',
    },
  },
  es: {
    title: 'Koma: mangas y libros en una sola ventana',
    chapter: 'Capítulo', go: 'Continuar', copy: 'Copiar', copied: 'Copiado', copyFail: 'El navegador no dejó copiarlo. Ya está seleccionado: tocá Ctrl+C.', pen: 'Resaltar en', erase: 'Limpiar',
    penNames: ['amarillo', 'verde', 'azul', 'rosa'],
    filters: ['Ninguno', 'Atenuado', 'Cálido', 'Invertido'],
    accents: ['Ámbar', 'Naranja', 'Arena', 'Índigo', 'Azul', 'Turquesa', 'Verde', 'Rosa'],
    scenes: ['Inicio', 'Biblioteca', 'Tiras largas', 'Dos páginas', 'Resaltador', 'Filtros nocturnos', 'Acentos'],
    mapLabel: 'Viñetas de esta página',
    book: ['La mesa verde', [
      'La primera noche que subí al faro, el viento golpeaba los vidrios como si quisiera entrar. Encontré sobre la mesa un cuaderno de tapas verdes, hinchado por la humedad, y una lámpara que todavía conservaba aceite.',
      'Quien cuidó esta luz antes que yo *1anotaba todo: la hora de la marea, los barcos que pasaban*, el color del cielo antes de cada tormenta.',
      '*2«El mar no avisa dos veces»*, había escrito en la primera página. Debajo, una lista de nombres tachados uno por uno, salvo el último.',
      'Aprendí el oficio leyendo esas notas. Una tarde de abril, el cuaderno dejó de hablar de barcos. Las páginas siguientes describían *3una luz que respondía desde el horizonte*, donde no había ninguna isla ni ningún puerto.',
    ]],
    has: ['Marcadores con nota', 'Avance automático, de 2 a 60 segundos por pantalla', 'Recorte de bordes vacíos, serie por serie', 'Catálogos de libros gratis (OPDS), como Project Gutenberg o tu propio Calibre', 'El progreso compartido entre computadoras con una carpeta sincronizada', 'Copia de seguridad en un solo archivo', 'Atajos para todo, y los podés cambiar', 'Español e inglés'],
    not: ['Búsqueda y copia de texto en los PDF', 'Enlaces que se puedan tocar en los EPUB', 'Libros con DRM', 'Catálogos OPDS que piden contraseña', 'Versión para celular o web'],
    steps: {
      win: 'Koma.exe', winGet: 'Descargala y abrila', winNote: 'No hay nada que instalar: ese archivo es todo el programa. Guardalo donde quieras. Para Windows 10 u 11 de 64 bits.',
      warn: 'Si Windows te avisa', warnNote: 'Si dice «Windows protegió su PC», elegí <b>Más información</b> y después <b>Ejecutar de todas formas</b>. Lo dice de los programas que todavía no conoce, y Koma no tiene una firma paga.',
      shell: 'O instalala sin ese aviso', shellNote: 'Abrí PowerShell desde el menú Inicio y pegá esto. No pide contraseña de administrador, y Koma aparece en el menú Inicio.',
      winWarn: 'Koma pasa sus pruebas en Windows, pero todavía poca gente la usó ahí. Si la probás, contanos en un issue cómo te fue.',
      line: 'Pegá esto en una terminal', lineNote: 'No pide contraseña, y Koma aparece en el menú de aplicaciones.',
      linux: 'Koma-Linux.AppImage', hand: 'O sin terminal', handNote: 'Descargá este archivo, permitile ejecutarse como programa en sus propiedades y abrilo. Para computadoras de 64 bits con una distribución de 2022 o más nueva.',
      java: 'Para leer series en línea no hay que instalar nada más: la primera vez, Koma descarga lo que necesita, hasta 240 MB.',
    },
  },
};

// Instalación: tiene que decir lo mismo que el README.
const RELEASE = 'https://github.com/Quiettdesu/Koma/releases/latest/download/';
const INSTALL = 'https://raw.githubusercontent.com/Quiettdesu/Koma/main/instalar.sh';
const LINUX = `(curl -fsSL ${INSTALL} || wget -qO- ${INSTALL}) | sh`;
const WINDOWS = 'irm https://raw.githubusercontent.com/Quiettdesu/Koma/main/instalar.ps1 | iex';
const SYSTEMS = ['Windows', 'Linux'];
