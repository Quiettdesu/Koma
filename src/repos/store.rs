//! Persistencia de `repos.json`: configuración de Suwayomi y URLs Koma de v0.1.
//!
//! La escritura siempre pasa por [`save_json`], que usa archivo temporal +
//! `rename` para evitar archivos truncados si la aplicación se interrumpe.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::core::storage::{load_json, save_json};
use crate::repos::suwayomi::{SuwayomiConfig, normalize_server_url};

/// Contenido de `repos.json`.
///
/// Los archivos de v0.1 (`{"repos": [...]}`) siguen siendo válidos: `suwayomi`
/// toma sus valores por defecto.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
struct ReposFile {
    #[serde(default)]
    suwayomi: SuwayomiConfig,
    #[serde(default)]
    repos: Vec<String>,
}

/// Configuración persistida: servidor Suwayomi y URLs Koma locales (v0.1).
#[derive(Debug, Clone)]
pub struct ReposStore {
    path: PathBuf,
    repos: Vec<String>,
    suwayomi: SuwayomiConfig,
}

impl ReposStore {
    /// Carga `repos.json`. Si no existe, empieza con la configuración por
    /// defecto. Si está corrupto, devuelve el error y un almacén vacío para no
    /// bloquear la aplicación.
    pub fn load_or_default(path: PathBuf) -> (Self, Option<String>) {
        match load_json::<ReposFile>(&path) {
            Ok(Some(file)) => {
                let mut repos: Vec<String> = Vec::new();
                for url in file.repos {
                    if let Ok(url) = validate_repo_url(&url)
                        && !repos.contains(&url)
                    {
                        repos.push(url);
                    }
                }
                let mut suwayomi = file.suwayomi;
                if let Ok(url) = normalize_server_url(&suwayomi.url) {
                    suwayomi.url = url;
                }
                (
                    Self {
                        path,
                        repos,
                        suwayomi,
                    },
                    None,
                )
            }
            Ok(None) => (
                Self {
                    path,
                    repos: Vec::new(),
                    suwayomi: SuwayomiConfig::default(),
                },
                None,
            ),
            Err(error) => (
                Self {
                    path,
                    repos: Vec::new(),
                    suwayomi: SuwayomiConfig::default(),
                },
                Some(error),
            ),
        }
    }

    pub fn repos(&self) -> &[String] {
        &self.repos
    }

    pub fn suwayomi_config(&self) -> SuwayomiConfig {
        self.suwayomi.clone()
    }

    /// Valida y persiste la configuración de Suwayomi de forma atómica.
    ///
    /// Devuelve la configuración normalizada (URL sin barra final) para
    /// mantener sincronizados los borradores de la UI.
    pub fn set_suwayomi_config(
        &mut self,
        config: SuwayomiConfig,
    ) -> Result<SuwayomiConfig, String> {
        let normalized = SuwayomiConfig {
            enabled: config.enabled,
            url: normalize_server_url(&config.url)?,
            auto_start: config.auto_start,
            executable: config.executable.trim().to_owned(),
        };
        let previous = std::mem::replace(&mut self.suwayomi, normalized.clone());
        if let Err(error) = self.persist() {
            self.suwayomi = previous;
            return Err(error);
        }
        Ok(normalized)
    }

    /// Valida, agrega y persiste una URL. No permite duplicados.
    pub fn add_url(&mut self, raw_url: &str) -> Result<String, String> {
        let url = validate_repo_url(raw_url)?;
        if self.repos.iter().any(|existing| existing == &url) {
            return Err("Esa URL ya está guardada.".to_owned());
        }

        self.repos.push(url.clone());
        if let Err(error) = self.persist() {
            self.repos.pop();
            return Err(error);
        }
        Ok(url)
    }

    /// Elimina la URL en `index` y persiste el cambio.
    pub fn remove(&mut self, index: usize) -> Result<String, String> {
        if index >= self.repos.len() {
            return Err("El repositorio indicado no existe.".to_owned());
        }

        let removed = self.repos.remove(index);
        if let Err(error) = self.persist() {
            self.repos.insert(index, removed);
            return Err(error);
        }
        Ok(removed)
    }

    fn persist(&self) -> Result<(), String> {
        let file = ReposFile {
            suwayomi: self.suwayomi.clone(),
            repos: self.repos.clone(),
        };
        save_json(&self.path, &file)
    }
}

/// Valida una URL de repositorio o índice de extensiones y la devuelve
/// recortada.
///
/// Reglas mínimas: esquema `http://` o `https://`, sin espacios y con un host
/// no vacío. Koma no descarga esta URL: en v0.2 se envía al servidor Suwayomi
/// para que él gestione el repositorio.
pub fn validate_repo_url(raw_url: &str) -> Result<String, String> {
    let url = raw_url.trim();
    if url.is_empty() {
        return Err("Ingresá una URL de repositorio.".to_owned());
    }
    if url.chars().any(char::is_whitespace) {
        return Err("La URL no puede contener espacios.".to_owned());
    }

    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .ok_or_else(|| "La URL debe empezar con http:// o https://.".to_owned())?;

    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    if host.is_empty() {
        return Err("La URL no tiene un host válido.".to_owned());
    }

    Ok(url.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_path(test_name: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "koma-repos-{test_name}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir.join("repos.json")
    }

    #[test]
    fn validates_only_http_urls_with_host() {
        assert_eq!(
            validate_repo_url("  https://example.org/koma/index.json  ").unwrap(),
            "https://example.org/koma/index.json"
        );
        assert!(validate_repo_url("http://localhost:8080/index.json").is_ok());
        assert!(validate_repo_url("").is_err());
        assert!(validate_repo_url("ftp://example.org/index.json").is_err());
        assert!(validate_repo_url("https://").is_err());
        assert!(validate_repo_url("https://example.org/con espacio").is_err());
        assert!(validate_repo_url("example.org/index.json").is_err());
    }

    #[test]
    fn add_list_persist_and_remove() {
        let path = temp_path("crud");
        let (mut store, error) = ReposStore::load_or_default(path.clone());
        assert!(error.is_none());
        assert!(store.repos().is_empty());

        let first = "https://example.org/koma/index.json";
        let second = "https://otro.example/repo.json";
        assert_eq!(store.add_url(first).unwrap(), first);
        assert!(store.add_url(first).is_err(), "no debe permitir duplicados");
        assert!(store.add_url("no-es-url").is_err());
        store.add_url(second).unwrap();

        let raw = fs::read_to_string(&path).unwrap();
        let json: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(json["repos"][0], first);
        assert_eq!(json["repos"][1], second);

        let (reloaded, error) = ReposStore::load_or_default(path.clone());
        assert!(error.is_none());
        assert_eq!(reloaded.repos(), &[first.to_owned(), second.to_owned()]);

        let mut store = reloaded;
        assert_eq!(store.remove(0).unwrap(), first);
        assert!(store.remove(99).is_err());

        let (after_remove, error) = ReposStore::load_or_default(path.clone());
        assert!(error.is_none());
        assert_eq!(after_remove.repos(), &[second.to_owned()]);

        fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn corrupt_file_reports_error_and_starts_empty() {
        let path = temp_path("corrupt");
        fs::write(&path, "{ esto no es json").unwrap();

        let (store, error) = ReposStore::load_or_default(path.clone());
        assert!(error.is_some());
        assert!(store.repos().is_empty());
        assert_eq!(store.suwayomi_config(), SuwayomiConfig::default());

        fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn legacy_repos_file_gets_default_suwayomi_config() {
        let path = temp_path("legacy");
        fs::write(
            &path,
            r#"{"repos":["https://example.org/koma/index.json"]}"#,
        )
        .unwrap();

        let (store, error) = ReposStore::load_or_default(path.clone());
        assert!(error.is_none());
        assert_eq!(store.repos().len(), 1);
        let config = store.suwayomi_config();
        assert!(config.enabled);
        assert_eq!(config.url, "http://127.0.0.1:4567");
        assert!(config.auto_start);
        assert!(config.executable.is_empty());

        fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn suwayomi_config_is_validated_and_persisted() {
        let path = temp_path("suwayomi");
        let (mut store, _) = ReposStore::load_or_default(path.clone());

        // Una URL inválida no modifica el estado ni el archivo.
        let invalid = SuwayomiConfig {
            enabled: true,
            url: "ftp://servidor".to_owned(),
            auto_start: true,
            executable: String::new(),
        };
        assert!(store.set_suwayomi_config(invalid).is_err());
        assert_eq!(store.suwayomi_config().url, "http://127.0.0.1:4567");

        let saved = store
            .set_suwayomi_config(SuwayomiConfig {
                enabled: false,
                url: "https://example.org/suwayomi/".to_owned(),
                auto_start: false,
                executable: " /opt/suwayomi/Suwayomi-Server.jar ".to_owned(),
            })
            .unwrap();
        assert!(!saved.enabled);
        assert_eq!(saved.url, "https://example.org/suwayomi");
        assert!(!saved.auto_start);
        assert_eq!(saved.executable, "/opt/suwayomi/Suwayomi-Server.jar");

        let raw = fs::read_to_string(&path).unwrap();
        let json: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(json["suwayomi"]["enabled"], false);
        assert_eq!(json["suwayomi"]["url"], "https://example.org/suwayomi");
        assert_eq!(json["suwayomi"]["auto_start"], false);
        assert_eq!(
            json["suwayomi"]["executable"],
            "/opt/suwayomi/Suwayomi-Server.jar"
        );
        assert!(json["repos"].is_array());
        // La escritura atómica no debe dejar temporales.
        assert!(!path.with_file_name(".repos.json.tmp").exists());

        let (reloaded, error) = ReposStore::load_or_default(path.clone());
        assert!(error.is_none());
        assert_eq!(reloaded.suwayomi_config(), saved);

        fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }
}
