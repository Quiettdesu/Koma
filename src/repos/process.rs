//! Ciclo de vida del Suwayomi-Server externo: descarga del JAR oficial,
//! arranque headless en `127.0.0.1` y terminación cuando Koma se cierra.
//!
//! Koma no incrusta Java ni el servidor: si no hay un JAR/ejecutable
//! configurado, descarga en su directorio de datos una versión fijada del JAR
//! oficial y, cuando el sistema no tiene Java 21 o superior, también el de
//! Eclipse Temurin (verificados por SHA-256). Ejecuta el servidor como proceso
//! hijo y lo termina al salir. Si ya hay un Suwayomi respondiendo en la URL configurada, Koma no
//! arranca ni se apropia de ese proceso.

use std::env;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use reqwest::Url;
use sha2::{Digest, Sha256};

use crate::core::hide_console;
use crate::repos::suwayomi::SuwayomiConfig;

/// Versión de Suwayomi-Server administrada por Koma.
pub const SUWAYOMI_VERSION: &str = "v2.4.2373";
pub const SUWAYOMI_JAR_FILE: &str = "Suwayomi-Server.jar";
pub const SUWAYOMI_JAR_URL: &str = "https://github.com/Suwayomi/Suwayomi-Server/releases/download/v2.4.2373/Suwayomi-Server-v2.4.2373.jar";
pub const SUWAYOMI_JAR_SHA256: &str =
    "dd05d523cc785b7acf90c9feac0bc84c53d5fb3af5ab2a33653646e2076e5217";
pub const SUWAYOMI_JAR_SIZE: u64 = 182_957_524;

/// Java (JRE de Eclipse Temurin) que Koma descarga si el sistema no tiene uno
/// que sirva. Al cambiar la versión se cambian las dos sumas: figuran como
/// `.sha256.txt` junto a cada archivo del release.
const JAVA_VERSION: &str = "21.0.13.1_2";
#[cfg(all(target_os = "linux", target_arch = "x86_64", target_env = "gnu"))]
const JAVA_PACKAGE: Option<(&str, &str)> = Some((
    "https://github.com/adoptium/temurin21-binaries/releases/download/jdk-21.0.13.1%2B2/OpenJDK21U-jre_x64_linux_hotspot_21.0.13.1_2.tar.gz",
    "18f44fab9065217f3ba61d0eef8a7b5f3c3713aa7293001b0d4ac10ede3850f0",
));
#[cfg(all(windows, target_arch = "x86_64"))]
const JAVA_PACKAGE: Option<(&str, &str)> = Some((
    "https://github.com/adoptium/temurin21-binaries/releases/download/jdk-21.0.13.1%2B2/OpenJDK21U-jre_x64_windows_hotspot_21.0.13.1_2.zip",
    "e15ee1e54a5a3b38027a09cedfa87bc3348d7dd3ce50866dd3d9671d7fffc6c1",
));
/// En los demás sistemas hay que tener Java instalado.
#[cfg(not(any(
    all(target_os = "linux", target_arch = "x86_64", target_env = "gnu"),
    all(windows, target_arch = "x86_64")
)))]
const JAVA_PACKAGE: Option<(&str, &str)> = None;

/// Límites explícitos de las descargas iniciales.
pub const DOWNLOAD_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
pub const DOWNLOAD_READ_TIMEOUT: Duration = Duration::from_secs(60);
const MAX_DOWNLOAD_BYTES: u64 = 320 * 1024 * 1024;

/// Tiempo máximo de espera a que el servidor recién lanzado responda.
pub const START_TIMEOUT: Duration = Duration::from_secs(90);
#[cfg(unix)]
const STOP_GRACE: Duration = Duration::from_secs(4);

/// Indica si la URL es un servidor HTTP local que Koma puede administrar y,
/// si lo es, devuelve el puerto en el que debe escuchar Suwayomi.
///
/// Solo se administran URLs `http://` sin subruta con host `127.0.0.1` o
/// `localhost`; un servidor remoto, HTTPS o detrás de un proxy se sondea pero
/// no se lanza.
pub fn local_server_port(base_url: &str) -> Option<u16> {
    let url = Url::parse(base_url.trim()).ok()?;
    if url.scheme() != "http" {
        return None;
    }
    let host = url.host_str()?;
    if !matches!(host, "127.0.0.1" | "localhost") {
        return None;
    }
    let path = url.path();
    if !path.is_empty() && path != "/" {
        return None;
    }
    url.port_or_known_default()
}

/// Si otro proceso ya escucha en `port`, explica cuál es y cómo cerrarlo.
/// Se llama cuando nadie contesta como Suwayomi: lanzar otro fallaría con un
/// error de base de datos bloqueada.
pub fn busy_port_message(port: u16) -> Option<String> {
    let error = std::net::TcpListener::bind(("127.0.0.1", port)).err()?;
    if error.kind() != std::io::ErrorKind::AddrInUse {
        return None;
    }
    let advice = port_owner(port).unwrap_or_else(|| {
        "Cerrá las otras ventanas de Koma o el programa que usa ese puerto.".to_owned()
    });
    Some(format!(
        "El puerto {port} está ocupado por algo que no responde como Suwayomi. {advice}"
    ))
}

/// PID del proceso que escucha en `port` y el comando para cerrarlo.
#[cfg(target_os = "linux")]
fn port_owner(port: u16) -> Option<String> {
    let suffix = format!(":{port:04X}");
    let inodes: Vec<String> = ["/proc/net/tcp", "/proc/net/tcp6"]
        .iter()
        .filter_map(|table| std::fs::read_to_string(table).ok())
        .flat_map(|table| {
            table
                .lines()
                .filter_map(|line| {
                    let fields: Vec<&str> = line.split_whitespace().collect();
                    let listening = fields.get(3) == Some(&"0A") && fields[1].ends_with(&suffix);
                    listening.then(|| format!("socket:[{}]", fields.get(9).unwrap_or(&"")))
                })
                .collect::<Vec<_>>()
        })
        .collect();
    let pid = std::fs::read_dir("/proc")
        .ok()?
        .flatten()
        .filter_map(|entry| entry.file_name().to_str()?.parse::<u32>().ok())
        .find(|pid| {
            std::fs::read_dir(format!("/proc/{pid}/fd")).is_ok_and(|fds| {
                fds.flatten().any(|fd| {
                    std::fs::read_link(fd.path()).is_ok_and(|link| {
                        inodes
                            .iter()
                            .any(|inode| link.as_os_str() == inode.as_str())
                    })
                })
            })
        })?;

    let (name, state, parent) = process_stat(pid)?;
    if state != 'T' {
        return Some(format!(
            "Lo usa {name} (PID {pid}). Cerralo con `kill {pid}` y reintentá la conexión."
        ));
    }
    // Suspendido (Ctrl+Z): también hay que cerrar el Koma que lo lanzó.
    let targets = match process_stat(parent) {
        Some((parent_name, 'T', _)) if parent_name == "koma" => format!("{parent} {pid}"),
        _ => pid.to_string(),
    };
    Some(format!(
        "Lo usa {name} (PID {pid}), que está suspendido. Cerralo con `kill -9 {targets}` y reintentá la conexión."
    ))
}

#[cfg(not(target_os = "linux"))]
fn port_owner(_port: u16) -> Option<String> {
    None
}

/// Nombre, estado y PID padre según `/proc/<pid>/stat`.
#[cfg(target_os = "linux")]
fn process_stat(pid: u32) -> Option<(String, char, u32)> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let (head, tail) = stat.rsplit_once(')')?;
    let name = head.split_once('(')?.1.to_owned();
    let mut fields = tail.split_whitespace();
    let state = fields.next()?.chars().next()?;
    let parent = fields.next()?.parse().ok()?;
    Some((name, state, parent))
}

/// Ruta del JAR administrado dentro del directorio de datos de Suwayomi.
pub fn managed_jar_path(suwayomi_dir: &Path) -> PathBuf {
    suwayomi_dir.join("bin").join(SUWAYOMI_JAR_FILE)
}

const LOG_LIMIT: u64 = 5 * 1024 * 1024;

/// Ruta del log de stdout/stderr del proceso Suwayomi.
pub fn log_file(suwayomi_dir: &Path) -> PathBuf {
    suwayomi_dir.join("suwayomi.log")
}

fn expand_home(raw: &str) -> PathBuf {
    let raw = raw.trim();
    let raw = raw
        .strip_prefix('"')
        .and_then(|inner| inner.strip_suffix('"'))
        .unwrap_or(raw);
    if let Some(rest) = raw.strip_prefix("~/").or_else(|| raw.strip_prefix("~\\"))
        && let Some(home) = env::var_os("HOME").or_else(|| env::var_os("USERPROFILE"))
    {
        return PathBuf::from(home).join(rest);
    }
    PathBuf::from(raw)
}

fn is_jar_path(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("jar"))
}

/// Prepara el comando para lanzar Suwayomi según la configuración:
///
/// 1. `executable` vacío: usa el JAR que viene con el programa o, si no hay,
///    el administrado (lo descarga si falta), con flags headless. Java se busca
///    en este orden: el que viene con el programa, el del sistema y el que
///    descarga Koma.
/// 2. `executable` apunta a un `.jar`: lo lanza con `java` y los mismos flags.
/// 3. `executable` apunta a otro ejecutable: lo ejecuta tal cual.
pub fn prepare_command(
    config: &SuwayomiConfig,
    suwayomi_dir: &Path,
    progress: &mut dyn FnMut(String),
) -> Result<Command, String> {
    let port = local_server_port(&config.url).ok_or_else(|| {
        "La URL configurada no es un servidor HTTP local administrable.".to_owned()
    })?;

    let executable = config.executable.trim();
    if !executable.is_empty() {
        let candidate = expand_home(executable);
        if !candidate.is_file() {
            return Err(format!(
                "No se encontró el JAR o ejecutable configurado para Suwayomi: {}",
                candidate.display()
            ));
        }
        if is_jar_path(&candidate) {
            let java = ensure_java(suwayomi_dir, progress)?;
            let mut command = build_java_command(&java, &candidate, suwayomi_dir, port);
            configure_stdio(&mut command, suwayomi_dir)?;
            return Ok(command);
        }
        let mut command = Command::new(&candidate);
        configure_stdio(&mut command, suwayomi_dir)?;
        return Ok(command);
    }

    let (bundled_jar, bundled_java) = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(bundled))
        .unwrap_or_default();
    let java = match bundled_java {
        Some(java) => java,
        None => ensure_java(suwayomi_dir, progress)?,
    };
    let jar = match bundled_jar {
        Some(jar) => jar,
        None => ensure_managed_jar(suwayomi_dir, progress)?,
    };
    let mut command = build_java_command(&java, &jar, suwayomi_dir, port);
    configure_stdio(&mut command, suwayomi_dir)?;
    Ok(command)
}

/// JAR y Java empaquetados junto a Koma:
/// `<carpeta>/suwayomi/Suwayomi-Server.jar` y `<carpeta>/suwayomi/jre/bin/java`.
fn bundled(exe_dir: &Path) -> (Option<PathBuf>, Option<PathBuf>) {
    let dir = exe_dir.join("suwayomi");
    let java = if cfg!(windows) { "java.exe" } else { "java" };
    let existing = |path: PathBuf| path.is_file().then_some(path);
    (
        existing(dir.join("Suwayomi-Server.jar")),
        existing(dir.join("jre").join("bin").join(java)),
    )
}

fn build_java_command(java: &Path, jar: &Path, suwayomi_dir: &Path, port: u16) -> Command {
    let root = suwayomi_dir.to_string_lossy();
    let mut command = Command::new(java);
    command
        // Topes para que no crezca sin límite y devuelva lo que no usa. Las
        // opciones que una versión de Java no conozca se ignoran.
        .args([
            "-XX:+IgnoreUnrecognizedVMOptions",
            "-XX:+UnlockExperimentalVMOptions",
            "-XX:+UseG1GC",
            "-Xms64m",
            "-Xmx768m",
            "-XX:MinHeapFreeRatio=10",
            "-XX:MaxHeapFreeRatio=30",
            "-XX:G1PeriodicGCInterval=300000",
            "-XX:TrimNativeHeapInterval=60000",
            "-XX:+UseCompactObjectHeaders",
            // Koma busca novedades por su cuenta.
            "-Dsuwayomi.tachidesk.config.server.globalUpdateInterval=0",
            "-Dsuwayomi.tachidesk.config.server.maxLogFiles=3",
        ])
        .env("MALLOC_ARENA_MAX", "2")
        .arg("-Dsuwayomi.tachidesk.config.server.ip=127.0.0.1")
        .arg(format!("-Dsuwayomi.tachidesk.config.server.port={port}"))
        .arg(format!("-Dsuwayomi.tachidesk.config.server.rootDir={root}"))
        .arg("-Dsuwayomi.tachidesk.config.server.initialOpenInBrowserEnabled=false")
        .arg("-Dsuwayomi.tachidesk.config.server.systemTrayEnabled=false")
        .arg("-Dsuwayomi.tachidesk.config.server.webUIEnabled=false")
        .arg("-Dsuwayomi.tachidesk.config.server.kcefEnabled=false")
        .arg("-jar")
        .arg(jar);
    // En Linux la prioridad baja se pone al lanzarlo (`prepare_child_process`).
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use windows_sys::Win32::System::Threading::{
            BELOW_NORMAL_PRIORITY_CLASS, CREATE_NO_WINDOW,
        };
        command.creation_flags(BELOW_NORMAL_PRIORITY_CLASS | CREATE_NO_WINDOW);
    }
    command
}

fn configure_stdio(command: &mut Command, suwayomi_dir: &Path) -> Result<(), String> {
    fs::create_dir_all(suwayomi_dir)
        .map_err(|error| format!("No se pudo crear {}: {error}", suwayomi_dir.display()))?;
    let log_path = log_file(suwayomi_dir);
    trim_log(&log_path, LOG_LIMIT);
    let log = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)
        .map_err(|error| format!("No se pudo abrir {}: {error}", log_path.display()))?;
    let error_log = log
        .try_clone()
        .map_err(|error| format!("No se pudo redirigir el log de Suwayomi: {error}"))?;
    command
        .stdin(Stdio::null())
        .stdout(Stdio::from(log))
        .stderr(Stdio::from(error_log));
    Ok(())
}

/// Si el log pasó el tope, se queda con el último cuarto.
fn trim_log(path: &Path, limit: u64) {
    if fs::metadata(path).is_ok_and(|meta| meta.len() > limit)
        && let Ok(mut file) = File::open(path)
    {
        let mut tail = Vec::new();
        if file.seek(SeekFrom::End(-((limit / 4) as i64))).is_ok()
            && file.read_to_end(&mut tail).is_ok()
        {
            // Si no se puede escribir, queda como estaba.
            let _ = fs::write(path, tail);
        }
    }
}

/// Comprueba que exista un Java 21+ ejecutable y devuelve su ruta y versión.
pub fn detect_java() -> Result<(PathBuf, Option<u32>), String> {
    let executable_name = if cfg!(windows) { "java.exe" } else { "java" };
    let mut candidates = Vec::new();
    if let Some(java_home) = env::var_os("JAVA_HOME").filter(|value| !value.is_empty()) {
        let candidate = PathBuf::from(java_home).join("bin").join(executable_name);
        if candidate.is_file() {
            candidates.push(candidate);
        }
    }
    candidates.push(PathBuf::from(executable_name));

    let mut failures = Vec::new();
    for candidate in candidates {
        let mut command = Command::new(&candidate);
        hide_console(&mut command);
        match command
            .arg("-version")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
        {
            Ok(output) => {
                let combined = format!(
                    "{}{}",
                    String::from_utf8_lossy(&output.stdout),
                    String::from_utf8_lossy(&output.stderr)
                );
                if !output.status.success() {
                    failures.push(format!("«{}» no pudo ejecutarse", candidate.display()));
                    continue;
                }
                let major = parse_java_major(&combined);
                if let Some(major) = major
                    && major < 21
                {
                    return Err(format!(
                        "Se requiere Java 21 o superior para iniciar Suwayomi (se encontró Java {major})."
                    ));
                }
                return Ok((candidate, major));
            }
            Err(error) => failures.push(format!("{}: {error}", candidate.display())),
        }
    }

    Err(format!(
        "No se encontró Java 21 o superior para iniciar Suwayomi. \
         Instalá un JRE/JDK 21+ o configurá un JAR/ejecutable externo. ({})",
        failures.join("; ")
    ))
}

/// Un Java 21+ para lanzar Suwayomi: el del sistema o, si no hay uno que
/// sirva, el que descarga Koma.
fn ensure_java(suwayomi_dir: &Path, progress: &mut dyn FnMut(String)) -> Result<PathBuf, String> {
    match (detect_java(), JAVA_PACKAGE) {
        (Ok((java, _)), _) => Ok(java),
        (Err(_), Some((url, sha256))) => ensure_managed_java(suwayomi_dir, url, sha256, progress),
        (Err(error), None) => Err(error),
    }
}

/// Descarga y descomprime Java en `bin/jre-<versión>` si todavía no está.
fn ensure_managed_java(
    suwayomi_dir: &Path,
    url: &str,
    sha256: &str,
    progress: &mut dyn FnMut(String),
) -> Result<PathBuf, String> {
    let bin = suwayomi_dir.join("bin");
    let home = bin.join(format!("jre-{JAVA_VERSION}"));
    let inside = Path::new("bin").join(if cfg!(windows) { "java.exe" } else { "java" });
    let java = home.join(&inside);
    if java.is_file() {
        return Ok(java);
    }

    let archive = bin.join("java.paquete");
    download_with_progress("Java", url, &archive, sha256, progress)?;
    progress("Descomprimiendo Java...".to_owned());
    // Se arma aparte y se renombra al final: nunca queda un Java a medias.
    let partial = bin.join(".jre.parcial");
    let _ = fs::remove_dir_all(&partial);
    let result = unpack(&archive, &partial).and_then(|()| {
        if !partial.join(&inside).is_file() {
            return Err("el paquete no trae Java".to_owned());
        }
        let _ = fs::remove_dir_all(&home);
        fs::rename(&partial, &home).map_err(|error| error.to_string())
    });
    let _ = fs::remove_file(&archive);
    if let Err(error) = result {
        let _ = fs::remove_dir_all(&partial);
        return Err(format!("No se pudo preparar Java para Suwayomi: {error}"));
    }
    remove_old_java(&bin, &home);
    Ok(java)
}

/// Borra los Java de versiones anteriores de Koma.
fn remove_old_java(bin: &Path, current: &Path) {
    for entry in fs::read_dir(bin).into_iter().flatten().flatten() {
        let path = entry.path();
        if path != current && entry.file_name().to_string_lossy().starts_with("jre-") {
            let _ = fs::remove_dir_all(path);
        }
    }
}

/// Descomprime un `.tar.gz` (Linux) o un `.zip` (Windows, cuyo `tar` los abre)
/// sin la carpeta que lo envuelve.
fn unpack(archive: &Path, dest: &Path) -> Result<(), String> {
    fs::create_dir_all(dest).map_err(|error| error.to_string())?;
    #[cfg(windows)]
    let mut command = crate::core::rar::tar();
    #[cfg(not(windows))]
    let mut command = Command::new("tar");
    let output = command
        .arg("-xf")
        .arg(archive)
        .arg("-C")
        .arg(dest)
        .arg("--strip-components=1")
        .stdin(Stdio::null())
        .output()
        .map_err(|error| format!("tar: {error}"))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&output.stderr).trim().to_owned())
    }
}

/// Extrae la versión mayor de la salida de `java -version`.
fn parse_java_major(output: &str) -> Option<u32> {
    let after_quote = output.split('"').nth(1)?;
    let version = after_quote.trim();
    let mut parts = version.split('.');
    let first = parts.next()?;
    if first == "1" {
        parts.next()?.parse().ok()
    } else {
        first.parse().ok()
    }
}

fn managed_jar_is_complete(path: &Path) -> bool {
    fs::metadata(path)
        .map(|metadata| metadata.is_file() && metadata.len() == SUWAYOMI_JAR_SIZE)
        .unwrap_or(false)
}

/// Devuelve la ruta del JAR administrado, descargándolo de forma atómica y
/// verificada si todavía no está completo.
pub fn ensure_managed_jar(
    suwayomi_dir: &Path,
    progress: &mut dyn FnMut(String),
) -> Result<PathBuf, String> {
    let jar_path = managed_jar_path(suwayomi_dir);
    if managed_jar_is_complete(&jar_path) {
        return Ok(jar_path);
    }

    download_with_progress(
        "Suwayomi-Server",
        SUWAYOMI_JAR_URL,
        &jar_path,
        SUWAYOMI_JAR_SHA256,
        progress,
    )?;

    if !managed_jar_is_complete(&jar_path) {
        let _ = fs::remove_file(&jar_path);
        return Err("El JAR de Suwayomi descargado no tiene el tamaño esperado.".to_owned());
    }
    Ok(jar_path)
}

/// `download_verified` contando el avance como «Descargando <name>... 42 %».
fn download_with_progress(
    name: &str,
    url: &str,
    dest: &Path,
    sha256: &str,
    progress: &mut dyn FnMut(String),
) -> Result<(), String> {
    progress(format!("Descargando {name} (primera vez)..."));
    let mut last_report = Instant::now() - Duration::from_secs(1);
    let mut last_percent: i32 = -1;
    download_verified(
        url,
        dest,
        sha256,
        MAX_DOWNLOAD_BYTES,
        &mut |downloaded, total| {
            let now = Instant::now();
            let percent = total
                .filter(|total| *total > 0)
                .map(|total| ((downloaded.min(total) * 100) / total) as i32);
            if now.duration_since(last_report) < Duration::from_millis(400) && percent != Some(100)
            {
                return;
            }
            last_report = now;
            match percent {
                Some(percent) => {
                    if percent != last_percent || percent == 100 {
                        last_percent = percent;
                        progress(format!("Descargando {name}... {percent} %"));
                    }
                }
                None => progress(format!(
                    "Descargando {name}... {:.1} MiB",
                    downloaded as f64 / (1024.0 * 1024.0)
                )),
            }
        },
    )
    .map_err(|error| format!("{name}: {error}"))
}

/// Descarga una URL a `dest` con límite de tamaño y verificación SHA-256.
/// Escribe primero en un temporal y lo renombra al final.
pub fn download_verified(
    url: &str,
    dest: &Path,
    expected_sha256: &str,
    max_bytes: u64,
    progress: &mut dyn FnMut(u64, Option<u64>),
) -> Result<(), String> {
    let client = reqwest::blocking::Client::builder()
        .connect_timeout(DOWNLOAD_CONNECT_TIMEOUT)
        .timeout(DOWNLOAD_READ_TIMEOUT)
        .user_agent(concat!("Koma/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|error| format!("No se pudo inicializar la descarga: {error}"))?;

    let response = client
        .get(url)
        .send()
        .map_err(|error| format!("No se pudo descargar: {error}"))?;
    let status = response.status();
    if !status.is_success() {
        return Err(format!("No se pudo descargar (HTTP {}).", status.as_u16()));
    }
    let total = response.content_length();
    if let Some(total) = total
        && total > max_bytes
    {
        return Err(format!(
            "El archivo excede el límite permitido ({} MiB).",
            max_bytes / (1024 * 1024)
        ));
    }

    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("No se pudo crear {}: {error}", parent.display()))?;
    }
    let file_name = dest
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "koma".to_owned());
    let temp_path = dest.with_file_name(format!(".{file_name}.download"));
    let _ = fs::remove_file(&temp_path);

    let mut file = File::create(&temp_path)
        .map_err(|error| format!("No se pudo crear {}: {error}", temp_path.display()))?;
    let mut hasher = Sha256::new();
    let mut reader = response.take(max_bytes + 1);
    let mut buffer = [0_u8; 64 * 1024];
    let mut downloaded = 0_u64;

    let write_result: Result<(), String> = (|| {
        loop {
            let read = reader
                .read(&mut buffer)
                .map_err(|error| format!("Se interrumpió la descarga: {error}"))?;
            if read == 0 {
                break;
            }
            downloaded += read as u64;
            if downloaded > max_bytes {
                return Err(format!(
                    "El archivo excede el límite permitido ({} MiB).",
                    max_bytes / (1024 * 1024)
                ));
            }
            hasher.update(&buffer[..read]);
            file.write_all(&buffer[..read])
                .map_err(|error| format!("No se pudo escribir el archivo: {error}"))?;
            progress(downloaded, total);
        }
        file.flush()
            .map_err(|error| format!("No se pudo escribir el archivo: {error}"))?;
        Ok(())
    })();
    drop(file);

    if let Err(error) = write_result {
        let _ = fs::remove_file(&temp_path);
        return Err(error);
    }

    let digest = hasher.finalize();
    let actual: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
    if !actual.eq_ignore_ascii_case(expected_sha256) {
        let _ = fs::remove_file(&temp_path);
        return Err("Lo descargado no coincide con la suma SHA-256 esperada; \
             se descartó el archivo."
            .to_owned());
    }

    if let Err(error) = fs::rename(&temp_path, dest) {
        let _ = fs::remove_file(&temp_path);
        return Err(format!("No se pudo guardar el archivo: {error}"));
    }
    Ok(())
}

/// Devuelve las últimas líneas del log del proceso, compactadas, para mostrar
/// un diagnóstico breve si Suwayomi falla al arrancar.
pub fn read_log_tail(path: &Path, max_chars: usize) -> String {
    let Ok(bytes) = fs::read(path) else {
        return String::new();
    };
    let text = String::from_utf8_lossy(&bytes);
    let lines: Vec<&str> = text
        .lines()
        .rev()
        .filter(|line| !line.trim().is_empty())
        .take(8)
        .collect();
    let compact = lines.into_iter().rev().collect::<Vec<_>>().join(" ");
    let compact = compact.split_whitespace().collect::<Vec<_>>().join(" ");
    let count = compact.chars().count();
    if count <= max_chars {
        compact
    } else {
        compact.chars().skip(count - max_chars).collect()
    }
}

/// Proceso Suwayomi lanzado por Koma. Al soltarse (o al terminar Koma) se
/// envía SIGTERM en Unix o se mata en Windows; si el proceso no responde en
/// `STOP_GRACE`, se fuerza la terminación.
pub struct ManagedProcess {
    child: Child,
    finished: bool,
    #[cfg(windows)]
    _job: Option<WindowsJob>,
}

impl ManagedProcess {
    pub fn spawn(mut command: Command) -> Result<Self, String> {
        prepare_child_process(&mut command);
        let child = command
            .spawn()
            .map_err(|error| format!("No se pudo iniciar el proceso de Suwayomi: {error}"))?;
        #[cfg(windows)]
        let _job = WindowsJob::assign(&child);
        Ok(Self {
            child,
            finished: false,
            #[cfg(windows)]
            _job,
        })
    }

    /// Devuelve `Some(estado)` si el proceso ya terminó.
    pub fn try_wait(&mut self) -> Option<ExitStatus> {
        match self.child.try_wait() {
            Ok(Some(status)) => {
                self.finished = true;
                Some(status)
            }
            _ => None,
        }
    }

    /// Termina el proceso de forma ordenada y espera a que salga. Si no sale
    /// dentro de `STOP_GRACE`, lo mata.
    pub fn stop(&mut self) {
        if self.finished {
            return;
        }
        if self.try_wait().is_some() {
            return;
        }

        #[cfg(unix)]
        unsafe {
            libc::kill(self.child.id() as libc::pid_t, libc::SIGTERM);
        }
        #[cfg(windows)]
        {
            let _ = self.child.kill();
        }

        #[cfg(unix)]
        {
            let deadline = Instant::now() + STOP_GRACE;
            loop {
                match self.child.try_wait() {
                    Ok(Some(_)) => break,
                    Ok(None) if Instant::now() < deadline => {
                        std::thread::sleep(Duration::from_millis(50));
                    }
                    _ => {
                        let _ = self.child.kill();
                        let _ = self.child.wait();
                        break;
                    }
                }
            }
        }
        #[cfg(windows)]
        {
            let _ = self.child.wait();
        }
        self.finished = true;
    }
}

impl Drop for ManagedProcess {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(target_os = "linux")]
fn prepare_child_process(command: &mut Command) {
    use std::os::unix::process::CommandExt;

    unsafe {
        command.pre_exec(|| {
            // Si el proceso padre de Koma muere (incluso por SIGKILL), el
            // kernel envía SIGTERM a Suwayomi para no dejar procesos huérfanos.
            let _ = libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM as libc::c_ulong);
            // Arrancar no le quita procesador a la ventana.
            let _ = libc::nice(5);
            Ok(())
        });
    }
}

#[cfg(not(target_os = "linux"))]
fn prepare_child_process(_command: &mut Command) {}

#[cfg(windows)]
struct WindowsJob(isize);

#[cfg(windows)]
unsafe impl Send for WindowsJob {}

#[cfg(windows)]
impl WindowsJob {
    fn assign(child: &Child) -> Option<Self> {
        use std::mem::size_of;
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
        use windows_sys::Win32::System::JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
            SetInformationJobObject,
        };

        unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if job.is_null() {
                return None;
            }
            let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let configured = SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                &info as *const _ as *const std::ffi::c_void,
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            );
            if configured == 0 {
                CloseHandle(job);
                return None;
            }
            let process = child.as_raw_handle() as HANDLE;
            if AssignProcessToJobObject(job, process) == 0 {
                CloseHandle(job);
                return None;
            }
            Some(Self(job as isize))
        }
    }
}

#[cfg(windows)]
impl Drop for WindowsJob {
    fn drop(&mut self) {
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(self.0 as *mut std::ffi::c_void);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::Arc;
    use std::thread;

    #[test]
    fn bundled_files_are_used_only_when_present() {
        let dir = std::env::temp_dir().join(format!("koma-bundled-{}", std::process::id()));
        assert_eq!(bundled(&dir), (None, None));
        let jar = dir.join("suwayomi").join("Suwayomi-Server.jar");
        std::fs::create_dir_all(jar.parent().unwrap()).unwrap();
        std::fs::write(&jar, b"jar").unwrap();
        assert_eq!(bundled(&dir), (Some(jar), None));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn only_local_root_http_urls_are_manageable() {
        assert_eq!(local_server_port("http://127.0.0.1:4567"), Some(4567));
        assert_eq!(local_server_port("http://localhost:4567/"), Some(4567));
        assert_eq!(local_server_port("http://127.0.0.1"), Some(80));
        assert_eq!(local_server_port("https://127.0.0.1:4567"), None);
        assert_eq!(local_server_port("http://192.168.1.20:4567"), None);
        assert_eq!(local_server_port("http://127.0.0.1:4567/suwayomi"), None);
        assert_eq!(local_server_port("no-es-url"), None);
    }

    #[test]
    fn a_busy_port_is_reported_with_its_owner() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let message = busy_port_message(port).expect("el puerto está ocupado");
        assert!(message.contains(&port.to_string()), "{message}");
        #[cfg(target_os = "linux")]
        assert!(
            message.contains(&format!("PID {}", std::process::id())),
            "{message}"
        );
        drop(listener);
        // Un proceso que lance otra prueba hereda el socket hasta que arranca.
        let deadline = Instant::now() + Duration::from_secs(2);
        while busy_port_message(port).is_some() {
            assert!(Instant::now() < deadline, "el puerto no se liberó");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn java_version_parser_handles_common_formats() {
        assert_eq!(
            parse_java_major("openjdk version \"27.0.1.1\" 2026-11-17"),
            Some(27)
        );
        assert_eq!(
            parse_java_major("openjdk version \"21\" 2023-09-19"),
            Some(21)
        );
        assert_eq!(parse_java_major("java version \"1.8.0_392\""), Some(8));
        assert_eq!(parse_java_major("sin versión"), None);
    }

    #[test]
    fn managed_java_command_is_headless_and_uses_configured_port() {
        let dir = std::env::temp_dir().join("koma-suwayomi-args");
        let command = build_java_command(
            Path::new("java"),
            Path::new("/tmp/Suwayomi-Server.jar"),
            &dir,
            4599,
        );
        let args: Vec<String> = command
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        assert!(args.contains(&"-Dsuwayomi.tachidesk.config.server.port=4599".to_owned()));
        assert!(args.contains(&"-Dsuwayomi.tachidesk.config.server.ip=127.0.0.1".to_owned()));
        assert!(args.contains(
            &"-Dsuwayomi.tachidesk.config.server.initialOpenInBrowserEnabled=false".to_owned()
        ));
        assert!(
            args.contains(&"-Dsuwayomi.tachidesk.config.server.systemTrayEnabled=false".to_owned())
        );
        assert!(args.contains(&"-Dsuwayomi.tachidesk.config.server.webUIEnabled=false".to_owned()));
        assert!(args.contains(&"-Dsuwayomi.tachidesk.config.server.kcefEnabled=false".to_owned()));
        let jar = args.iter().position(|arg| arg == "-jar").unwrap();
        let heap = args.iter().position(|arg| arg == "-Xmx768m").unwrap();
        assert!(heap < jar);
        assert!(args.contains(&"/tmp/Suwayomi-Server.jar".to_owned()));
        assert!(
            args.iter()
                .any(|arg| arg.starts_with("-Dsuwayomi.tachidesk.config.server.rootDir="))
        );
    }

    #[test]
    fn a_big_log_keeps_only_its_end() {
        let path = std::env::temp_dir().join(format!("koma-trim-{}.log", std::process::id()));
        fs::write(&path, b"0123456789").unwrap();
        trim_log(&path, 20);
        assert_eq!(fs::read(&path).unwrap(), b"0123456789");
        trim_log(&path, 8);
        assert_eq!(fs::read(&path).unwrap(), b"89");
        fs::remove_file(&path).unwrap();
    }

    fn sha256_hex(bytes: &[u8]) -> String {
        let mut hasher = Sha256::new();
        hasher.update(bytes);
        hasher
            .finalize()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }

    fn spawn_download_server(body: Vec<u8>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let body = Arc::new(body);
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let body = Arc::clone(&body);
                thread::spawn(move || {
                    let mut stream = stream;
                    let mut request = [0_u8; 2048];
                    let _ = stream.read(&mut request);
                    let header = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = stream.write_all(header.as_bytes());
                    let _ = stream.write_all(&body);
                });
            }
        });
        format!("http://{address}/file")
    }

    #[test]
    fn download_verified_checks_hash_and_writes_atomically() {
        let dir =
            std::env::temp_dir().join(format!("koma-suwayomi-download-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let body = b"contenido de prueba del jar".to_vec();
        let url = spawn_download_server(body.clone());
        let dest = dir.join("bin").join("Suwayomi-Server.jar");

        let error = download_verified(
            &url,
            &dest,
            "0000000000000000000000000000000000000000000000000000000000000000",
            1024,
            &mut |_, _| {},
        )
        .unwrap_err();
        assert!(error.contains("SHA-256"));
        assert!(!dest.exists());
        assert!(
            !dir.join("bin")
                .join(".Suwayomi-Server.jar.download")
                .exists()
        );

        download_verified(&url, &dest, &sha256_hex(&body), 1024, &mut |_, _| {}).unwrap();
        assert_eq!(fs::read(&dest).unwrap(), body);
        assert!(
            !dir.join("bin")
                .join(".Suwayomi-Server.jar.download")
                .exists()
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    /// Un paquete como los de Temurin: todo dentro de una carpeta.
    fn java_package(dir: &Path, files: &[&str]) -> Vec<u8> {
        #[cfg(windows)]
        {
            let _ = dir;
            let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
            for file in files {
                let options = zip::write::SimpleFileOptions::default();
                zip.start_file(format!("jdk-jre/{file}"), options).unwrap();
                zip.write_all(b"java").unwrap();
            }
            zip.finish().unwrap().into_inner()
        }
        #[cfg(not(windows))]
        {
            for file in files {
                let path = dir.join("jdk-jre").join(file);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(path, b"java").unwrap();
            }
            let output = Command::new("tar")
                .args(["-czf", "-", "-C"])
                .arg(dir)
                .arg("jdk-jre")
                .output()
                .unwrap();
            fs::remove_dir_all(dir.join("jdk-jre")).unwrap();
            output.stdout
        }
    }

    #[test]
    fn managed_java_is_downloaded_once_and_replaces_the_old_one() {
        let dir = std::env::temp_dir().join(format!("koma-java-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let old = dir.join("bin").join("jre-vieja");
        fs::create_dir_all(&old).unwrap();

        let broken = java_package(&dir, &["leeme.txt"]);
        let url = spawn_download_server(broken.clone());
        ensure_managed_java(&dir, &url, &sha256_hex(&broken), &mut |_| {}).unwrap_err();
        assert!(old.exists());

        let package = java_package(&dir, &["bin/java", "bin/java.exe", "lib/modules"]);
        let url = spawn_download_server(package.clone());
        let java = ensure_managed_java(&dir, &url, &sha256_hex(&package), &mut |_| {}).unwrap();
        assert_eq!(fs::read(&java).unwrap(), b"java");
        let left: Vec<_> = fs::read_dir(dir.join("bin")).unwrap().flatten().collect();
        assert_eq!(left.len(), 1, "sobran archivos: {left:?}");

        // La segunda vez no toca la red.
        let again = ensure_managed_java(&dir, "http://127.0.0.1:1/", "", &mut |_| {}).unwrap();
        assert_eq!(again, java);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn managed_process_stops_on_drop() {
        let command = {
            let mut command = Command::new("sleep");
            command.arg("30");
            command
        };
        let mut process = ManagedProcess::spawn(command).unwrap();
        assert!(process.try_wait().is_none());
        let pid = process.child.id() as libc::pid_t;
        let started = Instant::now();
        drop(process);
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "detener el proceso no debe colgarse"
        );
        let alive = unsafe { libc::kill(pid, 0) } == 0;
        assert!(
            !alive,
            "el proceso hijo debe haber terminado al soltar ManagedProcess"
        );
    }
}
