# Code signing policy

[En español](#política-de-firma)

**Status:** the Windows files are not signed yet. Koma plans to apply to SignPath Foundation, which signs open source programs for free. Until then, Windows may warn that it doesn't know the program.

## Who does what

- **Committers and reviewers:** [Quiettdesu](https://github.com/Quiettdesu). Changes from anyone else are reviewed before they are merged.
- **Approver:** [Quiettdesu](https://github.com/Quiettdesu). Every release is approved by hand before it is signed.

## How the files are made

- `Koma.exe` and `Koma-Setup.exe` are built by the [Descargas](../.github/workflows/descargas.yml) workflow on GitHub's machines, from the public code of the release's tag.
- Only Koma's own files are signed: the program, its installer and its uninstaller.
- Suwayomi and Java are other projects. They don't come with it: Koma downloads them if you read online, and checks that they are the expected files. Koma doesn't sign them.

## Privacy

Koma has no accounts, ads or usage statistics. This program will not transfer any information to other networked systems unless specifically requested by the user or the person installing or operating it. What you turn on connects to:

- **Online series:** GitHub, to download Suwayomi and Java, and the sites of the extensions you install, through Suwayomi, which runs on your PC.
- **Book catalogs (OPDS):** the catalog you open.
- **AniList:** only if you connect your account; Koma sends the chapter you reached. AniList's own terms apply.
- **Sync between PCs:** writes to the folder you choose. Sending it to another PC is up to the program you use for that folder.

## Report a problem

If a signed file does something it shouldn't, report it as explained in [SECURITY.md](../SECURITY.md).

---

# Política de firma

**Estado:** los archivos de Windows todavía no están firmados. Koma piensa pedirle la firma a SignPath Foundation, que firma gratis programas de código abierto. Mientras tanto, Windows puede avisar que no conoce el programa.

## Quién hace qué

- **Escribe y revisa los cambios:** [Quiettdesu](https://github.com/Quiettdesu). Lo que manda otra persona se revisa antes de sumarlo.
- **Aprueba:** [Quiettdesu](https://github.com/Quiettdesu). Cada versión se aprueba a mano antes de firmarse.

## Cómo se arman los archivos

- `Koma.exe` y `Koma-Setup.exe` los arma el workflow [Descargas](../.github/workflows/descargas.yml) en las máquinas de GitHub, con el código público de la etiqueta de esa versión.
- Se firma solo lo propio: el programa, su instalador y su desinstalador.
- Suwayomi y Java son otros proyectos. No vienen adentro: Koma los descarga si leés en línea y comprueba que sean los archivos esperados. Koma no los firma.

## Privacidad

Koma no tiene cuentas, publicidad ni estadísticas de uso. No manda información a otros sistemas salvo que lo pida quien lo usa o lo instala. Lo que actives se conecta con:

- **Series en línea:** GitHub, para descargar Suwayomi y Java, y los sitios de las extensiones que instales, a través de Suwayomi, que corre en tu PC.
- **Catálogos de libros (OPDS):** el catálogo que abras.
- **AniList:** solo si conectás tu cuenta; Koma manda el capítulo al que llegaste. Ahí rigen los términos de AniList.
- **Sincronización entre computadoras:** escribe en la carpeta que elijas. Llevarla a otra computadora es cosa del programa que uses para esa carpeta.

## Informar un problema

Si un archivo firmado hace algo que no debería, informalo como explica [SECURITY.md](../SECURITY.md#seguridad).

---

# Activar la firma (para quien mantiene Koma)

Cuando SignPath Foundation acepte el proyecto:

1. En SignPath, crear el proyecto `koma` con este repositorio, vincularle el sistema de armado «GitHub.com» y crear las dos configuraciones con los archivos de `empaquetado/windows/signpath/`: `programa` e `instalador`. La política de firma tiene que llamarse `release-signing`.
2. En GitHub, **Settings > Secrets and variables > Actions**: la variable `SIGNPATH_ORGANIZACION` con el identificador de la organización y el secreto `SIGNPATH_API_TOKEN`.
3. Cambiar el «Estado» de arriba, en los dos idiomas, por la frase que pide SignPath: «Free code signing provided by [SignPath.io](https://about.signpath.io), certificate by [SignPath Foundation](https://signpath.org)». Actualizar también el README y `empaquetado/notas.md`.

Desde ahí, al subir una etiqueta `v*` el workflow pide dos firmas y espera hasta dos horas cada una: primero lo de adentro, después el instalador. Hay que aprobar las dos en SignPath. Sin esa variable, todo se arma sin firmar, como hasta ahora.
