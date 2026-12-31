# Contributing to Koma

[En español](#cómo-colaborar)

Thanks for helping. You can write in English or Spanish, in issues and in pull requests.

## Where each thing goes

- **A bug:** open an issue with the bug template.
- **An idea, a question or «show your setup»:** use [Discussions](https://github.com/Quiettdesu/Koma/discussions).
- **A small change** (a fix, a text, a translation): send the pull request directly.
- **A big change** (a new feature, a new dependency, a change to how data is stored): open an issue first, so we agree before you spend your time.
- **A security problem:** don't open an issue; see [SECURITY.md](SECURITY.md).

## No sources

Koma includes no content and recommends no source. Pull requests and issues that add extension repositories, sites or links to chapters are not accepted.

## Before sending a pull request

Build instructions are in the [README](README.md#build-and-run). Then:

```bash
cargo fmt --check && cargo clippy --all-targets && cargo test
```

The same checks run on Linux and Windows for every pull request.

- Every interface string goes in both languages: `lang.pick("español", "english")`.
- The UI thread never waits for the network or slow disk work.
- Code comments and commit messages are in Spanish; if you prefer English, that's fine.
- If you change what Koma does, update the README (both languages).

The design is described in [ARCHITECTURE.md](ARCHITECTURE.md) (in Spanish).

## Using AI

It is welcome; Koma is made with it. Say so in the pull request, and make sure you understand what you send: you may be asked to explain it.

## What to expect

You will get an answer, even if it is just «I'll look on Saturday». Accepted pull requests are merged as a single commit (squash). If something is not accepted, you will be told why.

Koma is [GPL-3.0](LICENSE) (version 3 only), and what you contribute is published under the same license.

---

# Cómo colaborar

Gracias por ayudar. Podés escribir en español o en inglés, en issues y en pull requests.

## Dónde va cada cosa

- **Un error:** abrí un issue con la plantilla de error.
- **Una idea, una pregunta o «mostrá tu versión»:** usá [Discussions](https://github.com/Quiettdesu/Koma/discussions).
- **Un cambio chico** (un arreglo, un texto, una traducción): mandá el pull request directo.
- **Un cambio grande** (una función nueva, una dependencia nueva, un cambio en cómo se guardan los datos): abrí antes un issue, así nos ponemos de acuerdo antes de que gastes tu tiempo.
- **Un problema de seguridad:** no abras un issue; mirá [SECURITY.md](SECURITY.md).

## Nada de fuentes

Koma no incluye contenido ni recomienda fuentes. No se aceptan pull requests ni issues que agreguen repositorios de extensiones, sitios o enlaces a capítulos.

## Antes de mandar un pull request

Cómo compilar está en el [README](README.md#instalar-y-ejecutar). Después:

```bash
cargo fmt --check && cargo clippy --all-targets && cargo test
```

Los mismos chequeos corren en Linux y Windows en cada pull request.

- Todo texto de la interfaz va en los dos idiomas: `lang.pick("español", "english")`.
- El hilo de la interfaz nunca espera a la red ni al disco lento.
- Los comentarios del código y los mensajes de commit van en español; si preferís inglés, está bien.
- Si cambiás lo que hace Koma, actualizá el README (los dos idiomas).

El diseño está descrito en [ARCHITECTURE.md](ARCHITECTURE.md).

## Uso de IA

Se puede; Koma está hecho así. Contalo en el pull request y asegurate de entender lo que mandás: puede que te pidan explicarlo.

## Qué esperar

Vas a tener respuesta, aunque sea «lo miro el sábado». Los pull requests aceptados entran como un solo commit (squash). Si algo no se acepta, se explica por qué.

Koma es [GPL-3.0](LICENSE) (solo la versión 3), y lo que aportes se publica con la misma licencia.
