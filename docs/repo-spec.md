# Especificación de repositorios de Koma

**Versión del contrato:** `schema_version: 1`  
**Estado en Koma v0.2:** la aplicación conserva la lista de URLs locales en
`repos.json` («URLs Koma locales (v0.1)»), pero todavía no descarga documentos
de este contrato. El catálogo online y las extensiones se gestionan mediante un
servidor Suwayomi externo (ver [`ARCHITECTURE.md`](../ARCHITECTURE.md)).

## 1. Objetivo

Un repositorio de Koma es un conjunto de **documentos JSON estáticos** servidos
por HTTP(S). Separa la aplicación del contenido: Koma aporta el lector y el
repositorio aporta metadatos y URLs de imágenes, sin código ejecutable.

Está inspirado en la idea de `index.min.json` de Mihon/Tachiyomi (una URL
descubrible que lista fuentes), pero es independiente de Android y de APK:
no hay extensiones compiladas, ni scripts, ni scrapers empaquetados.

Principios:

- Solo datos: JSON UTF-8 e imágenes directas (`.jpg`, `.jpeg`, `.png`, `.webp`).
- Sin APK, código, HTML generado, JavaScript ni archivos comprimidos ejecutables.
- Todos los documentos declaran `schema_version`.
- Los campos desconocidos se ignoran; los campos opcionales nuevos no rompen el
  contrato. Cualquier cambio incompatible incrementa `schema_version`.

## 2. Documentos y resolución de URLs

El flujo tiene tres niveles:

```text
URL guardada en repos.json
  └─ índice (index.json)
       └─ catálogo por fuente (catalog.json)
            └─ manifiesto por capítulo (chapter.json) → páginas
```

Todas las referencias (`catalog`, `cover`, `manifest`, `pages`) son URLs:

- **Relativas** al documento que las contiene (recomendado). Por ejemplo, si el
  índice está en `https://ejemplo.org/koma/index.json`, el valor
  `catalogs/demo.json` resuelve a `https://ejemplo.org/koma/catalogs/demo.json`.
- **Absolutas**, únicamente con esquema `http://` o `https://`.
- Se rechazan otros esquemas (`file:`, `javascript:`, `data:`, etc.) y rutas
  relativas que intenten salir del directorio base del repositorio.

Los identificadores (`id`) son slugs en minúsculas: `^[a-z0-9][a-z0-9_-]*$`.
Deben ser únicos dentro de su ámbito (repositorio, fuente, serie o capítulo).

## 3. Índice del repositorio

Es el documento cuya URL se guarda en `repos.json`. Nombre sugerido:
`index.json`.

```json
{
  "schema_version": 1,
  "id": "koma-demo",
  "name": "Repositorio Demo",
  "description": "Catálogo de ejemplo para Koma.",
  "sources": [
    {
      "id": "demo-webtoon",
      "name": "Demo Webtoon",
      "language": "es",
      "catalog": "catalogs/demo-webtoon.json"
    }
  ]
}
```

| Campo | Tipo | Obligatorio | Descripción |
| --- | --- | --- | --- |
| `schema_version` | entero | sí | Debe ser `1`. |
| `id` | string | sí | Identificador del repositorio. |
| `name` | string | sí | Nombre visible. |
| `description` | string | no | Descripción breve. |
| `sources` | array | sí | Al menos una fuente. |
| `sources[].id` | string | sí | Identificador único dentro del repositorio. |
| `sources[].name` | string | sí | Nombre visible de la fuente. |
| `sources[].language` | string | sí | Etiqueta BCP 47 (`es`, `es-AR`, `en`, …). |
| `sources[].catalog` | URL | sí | Catálogo de series de la fuente. |

## 4. Catálogo de una fuente

```json
{
  "schema_version": 1,
  "source_id": "demo-webtoon",
  "series": [
    {
      "id": "solo-nivel-100",
      "title": "Solo Nivel 100",
      "type": "manhwa",
      "cover": "covers/solo-nivel-100.webp",
      "description": "Sinopsis breve de la serie.",
      "chapters": [
        {
          "id": "cap-001",
          "title": "Capítulo 1",
          "number": 1,
          "manifest": "chapters/solo-nivel-100/cap-001.json"
        }
      ]
    }
  ]
}
```

| Campo | Tipo | Obligatorio | Descripción |
| --- | --- | --- | --- |
| `schema_version` | entero | sí | Debe ser `1`. |
| `source_id` | string | sí | Debe coincidir con la fuente del índice. |
| `series` | array | sí | Puede estar vacío si la fuente no tiene títulos. |
| `series[].id` | string | sí | Identificador único dentro de la fuente. |
| `series[].title` | string | sí | Título visible. |
| `series[].type` | string | sí | `manhwa`, `manga` o `book`. |
| `series[].cover` | URL | sí | Imagen de portada. |
| `series[].description` | string | no | Sinopsis. |
| `series[].chapters` | array | sí | Capítulos en orden de lectura. |
| `chapters[].id` | string | sí | Identificador único dentro de la serie. |
| `chapters[].title` | string | sí | Título visible del capítulo. |
| `chapters[].number` | número | sí | Número de capítulo (ordenable, `>= 0`; admite decimales). |
| `chapters[].manifest` | URL | sí | Manifiesto de páginas del capítulo. |

## 5. Manifiesto de capítulo

```json
{
  "schema_version": 1,
  "series_id": "solo-nivel-100",
  "chapter_id": "cap-001",
  "pages": [
    "pages/solo-nivel-100/cap-001/01.webp",
    "pages/solo-nivel-100/cap-001/02.webp",
    "pages/solo-nivel-100/cap-001/03.webp"
  ]
}
```

| Campo | Tipo | Obligatorio | Descripción |
| --- | --- | --- | --- |
| `schema_version` | entero | sí | Debe ser `1`. |
| `series_id` | string | sí | Debe coincidir con la serie del catálogo. |
| `chapter_id` | string | sí | Debe coincidir con el capítulo del catálogo. |
| `pages` | array de URLs | sí | Al menos una página; el orden del array es el orden de lectura. |

Las páginas deben apuntar directamente a imágenes JPG, JPEG, PNG o WebP. No se
admiten páginas HTML ni archivos que requieran ejecutar código para extraer las
imágenes.

## 6. Ejemplo de árbol estático

```text
https://ejemplo.org/koma/
├── index.json
├── catalogs/
│   └── demo-webtoon.json
├── chapters/
│   └── solo-nivel-100/
│       └── cap-001.json
├── covers/
│   └── solo-nivel-100.webp
└── pages/
    └── solo-nivel-100/
        └── cap-001/
            ├── 01.webp
            ├── 02.webp
            └── 03.webp
```

## 7. Reglas de compatibilidad y seguridad

- Un cliente debe rechazar documentos con `schema_version` distinta de la que
  soporta; nunca debe interpretar versiones futuras como si fueran la 1.
- Los campos ausentes marcados como obligatorios invalidan el documento.
- Los textos son datos no confiables: se muestran como texto plano, nunca como
  HTML ni instrucciones para el cliente.
- Un repositorio no puede aportar código ejecutable, dependencias ni
  credenciales. Las URLs con userinfo (`https://usuario:clave@host`) deberían
  rechazarse en el cliente.
- Los límites de tamaño, tiempo de espera y número de páginas los define el
  cliente, no el repositorio.

## 8. Alcance en v0.2

`repos.json` tiene esta forma:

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
  ]
}
```

Los archivos de v0.1 con solo `repos` siguen siendo válidos: `suwayomi` toma
sus valores por defecto (`enabled = true`, `auto_start = true`, `url =
http://127.0.0.1:4567`, `executable = ""`). `auto_start` controla el arranque y
la parada automáticos del proceso Suwayomi local; `executable` es una ruta
opcional a un JAR o ejecutable propio. Las URLs de `repos` deben empezar con
`http://` o `https://`; Koma no realiza peticiones de red para este contrato
JSON local.
La descarga de índices, catálogos y páginas de este contrato queda para
versiones posteriores. La integración con Suwayomi usa su propia API GraphQL y
no consume estos índices.

Las preferencias de interfaz (idioma, tema, asistente inicial, idiomas
preferidos, filtro adulto, grilla/lista y zoom del lector) se guardan aparte en
`settings.json` dentro del directorio de datos de Koma; no forman parte de
`repos.json` ni de este contrato.
