//! Paquetes de terceros (fase 7): personajes y conectores versionados.
//!
//! Código puro: un paquete es un manifiesto (id, versión, licencia y entradas)
//! más su contenido. Instalar exige manifiesto sano, entradas aisladas dentro
//! de la raíz del paquete, nada de código ejecutable y firma de un firmante de
//! confianza sobre el contenido exacto. Desinstalar no toca el núcleo.

use std::collections::BTreeMap;

/// Tipo de paquete.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackageKind {
    /// Personaje con recursos declarados en el manifiesto.
    Character,
    /// Conector versionado para el catálogo.
    Connector,
}

/// Manifiesto declarado por el paquete.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageManifest {
    pub id: String,
    pub name: String,
    pub kind: PackageKind,
    /// Versión `MAYOR.MENOR.PARCHE`.
    pub version: String,
    /// Licencia SPDX o texto equivalente; obligatoria y no vacía.
    pub license: String,
    /// Entradas (rutas relativas) que el paquete declara traer.
    pub entries: Vec<String>,
    /// Firma Ed25519 sobre `signing_bytes`.
    pub signature: Vec<u8>,
}

/// Por qué un paquete no se instala.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PackageError {
    /// Versión que no es `MAYOR.MENOR.PARCHE` numérica.
    InvalidVersion(String),
    /// Sin licencia declarada.
    MissingLicense(String),
    /// Una entrada escapa de la raíz del paquete o es absoluta.
    UnsafeEntry(String),
    /// Una entrada parece código ejecutable; los paquetes son solo datos.
    ExecutableEntry(String),
    /// Falta el contenido de una entrada declarada (o sobra contenido no declarado).
    ContentMismatch(String),
    /// La firma no corresponde a un firmante de confianza para este contenido.
    BadSignature(String),
    /// Ya hay un paquete instalado con ese id y versión.
    DuplicatePackage(String),
}

impl std::fmt::Display for PackageError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidVersion(v) => {
                write!(f, "versión inválida «{v}» (se espera MAYOR.MENOR.PARCHE)")
            }
            Self::MissingLicense(id) => write!(f, "el paquete «{id}» no declara licencia"),
            Self::UnsafeEntry(entry) => write!(f, "entrada insegura «{entry}»"),
            Self::ExecutableEntry(entry) => write!(f, "entrada ejecutable «{entry}»"),
            Self::ContentMismatch(entry) => {
                write!(f, "el contenido no coincide con el manifiesto: «{entry}»")
            }
            Self::BadSignature(id) => {
                write!(f, "firma inválida o de firmante no confiable en «{id}»")
            }
            Self::DuplicatePackage(id) => write!(f, "ya está instalado «{id}»"),
        }
    }
}

impl std::error::Error for PackageError {}

/// Extensiones tratadas como código ejecutable: un paquete nunca trae código.
const EXECUTABLE_SUFFIXES: [&str; 8] = [
    ".exe", ".dll", ".so", ".dylib", ".bat", ".cmd", ".ps1", ".sh",
];

/// Parsea `MAYOR.MENOR.PARCHE` numérico; `None` si no cumple el formato.
pub fn parse_version(version: &str) -> Option<(u32, u32, u32)> {
    let mut parts = version.split('.');
    let major: u32 = parts.next()?.parse().ok()?;
    let minor: u32 = parts.next()?.parse().ok()?;
    let patch: u32 = parts.next()?.parse().ok()?;
    (parts.next().is_none()).then_some((major, minor, patch))
}

impl PackageManifest {
    /// Genera el mensaje v1 para firma externa. JSON compacto con archivos
    /// ordenados por ruta y sin la firma; propaga errores de serialización.
    pub fn signing_bytes(&self, files: &BTreeMap<String, String>) -> serde_json::Result<Vec<u8>> {
        let kind = match self.kind {
            PackageKind::Character => "character",
            PackageKind::Connector => "connector",
        };
        serde_json::to_vec(&(
            "boetos-package-v1",
            &self.id,
            &self.name,
            kind,
            &self.version,
            &self.license,
            &self.entries,
            files,
        ))
    }
}

/// Un paquete ya verificado e instalado.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledPackage {
    pub manifest: PackageManifest,
}

/// Registro de paquetes instalados, separado del núcleo.
#[derive(Debug, Clone, Default)]
pub struct PackageStore {
    installed: Vec<InstalledPackage>,
}

impl PackageStore {
    /// Registro vacío.
    pub fn new() -> Self {
        Self::default()
    }

    /// Paquetes instalados.
    pub fn installed(&self) -> &[InstalledPackage] {
        &self.installed
    }

    /// Verifica e instala un paquete con su contenido.
    ///
    /// Orden de chequeos: versión → licencia → aislamiento de entradas →
    /// ejecutables → contenido declarado → firma de un firmante confiable.
    pub fn install(
        &mut self,
        manifest: PackageManifest,
        files: &BTreeMap<String, String>,
        trusted_signers: &[[u8; 32]],
    ) -> Result<InstalledPackage, PackageError> {
        parse_version(&manifest.version)
            .ok_or_else(|| PackageError::InvalidVersion(manifest.version.clone()))?;
        if manifest.license.trim().is_empty() {
            return Err(PackageError::MissingLicense(manifest.id.clone()));
        }
        let mut seen = std::collections::HashSet::new();
        if manifest.entries.is_empty() {
            return Err(PackageError::ContentMismatch(manifest.id.clone()));
        }
        for entry in &manifest.entries {
            if !seen.insert(entry.to_ascii_lowercase()) {
                return Err(PackageError::ContentMismatch(entry.clone()));
            }
            if !is_safe_entry(entry) {
                return Err(PackageError::UnsafeEntry(entry.clone()));
            }
            if EXECUTABLE_SUFFIXES
                .iter()
                .any(|suffix| entry.to_lowercase().ends_with(suffix))
            {
                return Err(PackageError::ExecutableEntry(entry.clone()));
            }
        }
        if files.len() != manifest.entries.len()
            || manifest
                .entries
                .iter()
                .any(|entry| !files.contains_key(entry))
        {
            let offending = manifest
                .entries
                .iter()
                .chain(files.keys())
                .find(|entry| {
                    !files.contains_key(entry.as_str()) || !manifest.entries.contains(*entry)
                })
                .cloned()
                .unwrap_or_default();
            return Err(PackageError::ContentMismatch(offending));
        }
        let message = manifest
            .signing_bytes(files)
            .map_err(|_| PackageError::BadSignature(manifest.id.clone()))?;
        if !trusted_signers.iter().any(|key| {
            ring::signature::UnparsedPublicKey::new(&ring::signature::ED25519, key)
                .verify(&message, &manifest.signature)
                .is_ok()
        }) {
            return Err(PackageError::BadSignature(manifest.id.clone()));
        }
        if self
            .installed
            .iter()
            .any(|p| p.manifest.id == manifest.id && p.manifest.version == manifest.version)
        {
            return Err(PackageError::DuplicatePackage(manifest.id.clone()));
        }
        let installed = InstalledPackage { manifest };
        self.installed.push(installed.clone());
        Ok(installed)
    }

    /// Desinstala por id (todas sus versiones). Devuelve cuántas quitó.
    pub fn uninstall(&mut self, id: &str) -> usize {
        let before = self.installed.len();
        self.installed.retain(|p| p.manifest.id != id);
        before - self.installed.len()
    }
}

/// Una entrada es segura si es relativa, no vacía y ningún segmento es `..`.
fn is_safe_entry(entry: &str) -> bool {
    !entry.is_empty()
        && !entry.starts_with('/')
        && !entry.starts_with('\\')
        && !entry.contains(':')
        && !entry.contains('\\')
        && entry
            .split('/')
            .all(|s| !s.is_empty() && !s.ends_with(['.', ' ']) && !s.chars().any(char::is_control))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::signature::{Ed25519KeyPair, KeyPair};

    fn fixture_key() -> Ed25519KeyPair {
        Ed25519KeyPair::from_seed_unchecked(&[42; 32]).unwrap()
    }
    fn trusted() -> [[u8; 32]; 1] {
        [fixture_key().public_key().as_ref().try_into().unwrap()]
    }

    #[test]
    fn altered_metadata_and_duplicate_paths_are_rejected() {
        let (mut manifest, files) = third_party_character();
        manifest.version = "9.0.0".into();
        let mut store = PackageStore::new();
        assert!(matches!(
            store.install(manifest.clone(), &files, &trusted()),
            Err(PackageError::BadSignature(_))
        ));
        manifest.entries[1] = manifest.entries[0].clone();
        assert!(matches!(
            store.install(manifest, &files, &trusted()),
            Err(PackageError::ContentMismatch(_))
        ));
        assert!(store.installed().is_empty());
    }

    fn third_party_character() -> (PackageManifest, BTreeMap<String, String>) {
        let files: BTreeMap<String, String> = [
            (
                "character.json".to_string(),
                "{\"id\":\"zorro\"}".to_string(),
            ),
            ("art/body.svg".to_string(), "<svg/>".to_string()),
        ]
        .into_iter()
        .collect();
        let mut manifest = PackageManifest {
            id: "zorro".into(),
            name: "Zorro".into(),
            kind: PackageKind::Character,
            version: "1.2.0".into(),
            license: "MIT".into(),
            entries: files.keys().cloned().collect(),
            signature: vec![],
        };
        manifest.signature = fixture_key()
            .sign(&manifest.signing_bytes(&files).unwrap())
            .as_ref()
            .to_vec();
        (manifest, files)
    }

    #[test]
    fn a_third_party_package_installs_and_uninstalls_without_touching_the_core() {
        let (manifest, files) = third_party_character();
        let mut store = PackageStore::new();
        let installed = store.install(manifest, &files, &trusted()).unwrap();
        assert_eq!(installed.manifest.kind, PackageKind::Character);
        assert_eq!(store.installed().len(), 1);
        assert_eq!(store.uninstall("zorro"), 1);
        assert!(store.installed().is_empty());
        assert_eq!(store.uninstall("zorro"), 0);
    }

    #[test]
    fn tampered_content_fails_signature_verification() {
        let (manifest, mut files) = third_party_character();
        files.insert("art/body.svg".into(), "<svg>evil</svg>".into());
        let mut store = PackageStore::new();
        assert_eq!(
            store.install(manifest, &files, &trusted()).unwrap_err(),
            PackageError::BadSignature("zorro".into())
        );
        let (manifest2, files2) = third_party_character();
        assert_eq!(
            PackageStore::new()
                .install(manifest2, &files2, &[[1; 32]])
                .unwrap_err(),
            PackageError::BadSignature("zorro".into())
        );
    }

    #[test]
    fn unsafe_or_executable_entries_are_rejected() {
        let mut files: BTreeMap<String, String> = [("../evil.svg".to_string(), "x".to_string())]
            .into_iter()
            .collect();
        let mut manifest = PackageManifest {
            id: "evil".into(),
            name: "Evil".into(),
            kind: PackageKind::Connector,
            version: "0.1.0".into(),
            license: "MIT".into(),
            entries: files.keys().cloned().collect(),
            signature: vec![],
        };
        assert_eq!(
            PackageStore::new()
                .install(manifest.clone(), &files, &trusted())
                .unwrap_err(),
            PackageError::UnsafeEntry("../evil.svg".into())
        );
        files = [("run.exe".to_string(), "x".to_string())]
            .into_iter()
            .collect();
        manifest.entries = files.keys().cloned().collect();
        assert_eq!(
            PackageStore::new()
                .install(manifest, &files, &trusted())
                .unwrap_err(),
            PackageError::ExecutableEntry("run.exe".into())
        );
    }

    #[test]
    fn manifest_sanity_is_checked_before_signature() {
        let (mut manifest, files) = third_party_character();
        manifest.version = "1.2".into();
        assert_eq!(
            PackageStore::new()
                .install(manifest.clone(), &files, &trusted())
                .unwrap_err(),
            PackageError::InvalidVersion("1.2".into())
        );
        manifest.version = "1.2.0".into();
        manifest.license = "  ".into();
        assert_eq!(
            PackageStore::new()
                .install(manifest, &files, &trusted())
                .unwrap_err(),
            PackageError::MissingLicense("zorro".into())
        );
        assert_eq!(parse_version("2.0.1"), Some((2, 0, 1)));
        assert_eq!(parse_version("2.0"), None);
        assert_eq!(parse_version("v2.0.1"), None);
    }

    #[test]
    fn declared_entries_must_match_the_content_exactly() {
        let (manifest, mut files) = third_party_character();
        files.insert("extra.txt".into(), "sorpresa".into());
        assert_eq!(
            PackageStore::new()
                .install(manifest, &files, &trusted())
                .unwrap_err(),
            PackageError::ContentMismatch("extra.txt".into())
        );
    }
}
