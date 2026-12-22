//! Skills publicadas por servidores MCP (`io.modelcontextprotocol/skills`): forma de las
//! entradas y verificación de su contenido. No habla con la red ni guarda nada.
//!
//! El manifiesto solo prueba que lo leído es lo que el servidor anunció, no que sea de fiar:
//! el contenido sigue siendo texto externo. Quien aprueba, aprueba el manifiesto completo
//! ([`SkillEntry::manifest`]): cualquier archivo cambiado, agregado o quitado lo invalida.

use serde_json::Value;
use sha2::{Digest, Sha256};

/// Identificador de la extensión en las capacidades.
pub const EXTENSION: &str = "io.modelcontextprotocol/skills";
/// Topes por skill que recomienda la especificación.
pub const MAX_SKILL_FILES: usize = 512;
/// Tope de bytes del conjunto de archivos.
pub const MAX_SKILL_BYTES: u64 = 16 * 1024 * 1024;
const MAX_URI: usize = 2048;
const ENTRY_FILE: &str = "SKILL.md";

/// Por qué una skill no se admite. El texto es apto para mostrar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum SkillError {
    /// Nombre, descripción, URI o manifiesto fuera de lo admitido.
    #[error("la entrada de la skill no es válida")]
    Invalid,
    /// El servidor la genera en el momento, sin huellas que comprobar.
    #[error("la skill no publica un manifiesto de archivos")]
    Dynamic,
    /// El archivo pedido no está en el manifiesto.
    #[error("el archivo no forma parte de la skill")]
    Unlisted,
    /// El tamaño, la huella o el encabezado no coinciden con lo anunciado.
    #[error("el contenido no coincide con lo que anunció el servidor")]
    Mismatch,
}

/// Un archivo del manifiesto.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillFile {
    /// Dirección del recurso, dentro de la carpeta de la skill.
    pub uri: String,
    /// `sha256:` seguido de 64 dígitos hexadecimales en minúscula.
    pub digest: String,
    /// Bytes exactos.
    pub size: u64,
}

/// Una skill anunciada por un servidor. Su identidad es el par (servidor, `uri`): el nombre
/// es una etiqueta y puede repetirse entre servidores.
#[derive(Debug, Clone, PartialEq)]
pub struct SkillEntry {
    /// Dirección de su `SKILL.md`.
    pub uri: String,
    /// Nombre declarado.
    pub name: String,
    /// Descripción declarada.
    pub description: String,
    /// Encabezado completo, tal como lo anunció el servidor.
    pub frontmatter: Value,
    /// Todos sus archivos.
    pub files: Vec<SkillFile>,
}

fn clean_uri(uri: &str) -> bool {
    !uri.is_empty()
        && uri.len() <= MAX_URI
        && !uri.chars().any(|c| c.is_control() || c.is_whitespace())
        && !uri.contains("/../")
        && !uri.ends_with("/..")
}

impl SkillEntry {
    /// Lee una entrada de `skills/list` o `skills/get`.
    ///
    /// # Errores
    /// [`SkillError::Dynamic`] sin manifiesto; [`SkillError::Invalid`] si el nombre no sigue la
    /// especificación o no coincide con su carpeta, si falta `SKILL.md`, si un archivo está
    /// fuera de la carpeta o repetido, o si se superan los topes.
    pub fn parse(value: &Value) -> Result<Self, SkillError> {
        use SkillError::Invalid;
        let uri = value["uri"]
            .as_str()
            .filter(|u| clean_uri(u))
            .ok_or(Invalid)?;
        let frontmatter = value["frontmatter"].clone();
        let name = frontmatter["name"].as_str().ok_or(Invalid)?.to_owned();
        let description = frontmatter["description"]
            .as_str()
            .ok_or(Invalid)?
            .to_owned();
        let root = uri.strip_suffix(ENTRY_FILE).ok_or(Invalid)?;
        let folder = root
            .strip_suffix('/')
            .and_then(|r| r.rsplit('/').next())
            .ok_or(Invalid)?;
        if name.is_empty()
            || name.len() > 64
            || !name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            || folder != name
            || description.trim().is_empty()
            || description.chars().count() > 1024
        {
            return Err(Invalid);
        }
        if value["resources"] == "dynamic" {
            return Err(SkillError::Dynamic);
        }
        let listed = value["resources"].as_array().ok_or(Invalid)?;
        if listed.len() > MAX_SKILL_FILES {
            return Err(Invalid);
        }
        let mut files: Vec<SkillFile> = Vec::with_capacity(listed.len());
        let mut total = 0u64;
        for item in listed {
            let file = SkillFile {
                uri: item["uri"].as_str().ok_or(Invalid)?.to_owned(),
                digest: item["digest"].as_str().ok_or(Invalid)?.to_owned(),
                size: item["size"].as_u64().ok_or(Invalid)?,
            };
            let hex = file.digest.strip_prefix("sha256:").ok_or(Invalid)?;
            total = total.saturating_add(file.size);
            if !clean_uri(&file.uri)
                || !file.uri.starts_with(root)
                || hex.len() != 64
                || !hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
                || total > MAX_SKILL_BYTES
                || files.iter().any(|f| f.uri == file.uri)
            {
                return Err(Invalid);
            }
            files.push(file);
        }
        if !files.iter().any(|f| f.uri == uri) {
            return Err(Invalid);
        }
        Ok(Self {
            uri: uri.to_owned(),
            name,
            description,
            frontmatter,
            files,
        })
    }

    /// Texto canónico de lo que se aprueba: cada archivo con su huella y tamaño, ordenados.
    pub fn manifest(&self) -> String {
        let mut lines: Vec<String> = self
            .files
            .iter()
            .map(|f| format!("{} {} {}", f.uri, f.digest, f.size))
            .collect();
        lines.sort_unstable();
        lines.join("\n")
    }

    /// Convierte `reference` (una ruta relativa a la carpeta, o una URI completa) en un archivo
    /// del manifiesto. `None` es el `SKILL.md`.
    pub fn file(&self, reference: Option<&str>) -> Result<&SkillFile, SkillError> {
        let root = &self.uri[..self.uri.len() - ENTRY_FILE.len()];
        let wanted = match reference {
            None => self.uri.clone(),
            Some(r) if r.contains("://") => r.to_owned(),
            Some(r) => format!("{root}{}", r.trim_start_matches("./")),
        };
        self.files
            .iter()
            .find(|f| f.uri == wanted)
            .ok_or(SkillError::Unlisted)
    }

    /// Comprueba los bytes leídos de `file`: tamaño, SHA-256, texto UTF-8 y, en `SKILL.md`,
    /// que el encabezado sea campo por campo el anunciado.
    pub fn verify(&self, file: &SkillFile, bytes: &[u8]) -> Result<String, SkillError> {
        let digest = Sha256::digest(bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        if bytes.len() as u64 != file.size || file.digest != format!("sha256:{digest}") {
            return Err(SkillError::Mismatch);
        }
        let text = std::str::from_utf8(bytes).map_err(|_| SkillError::Mismatch)?;
        if file.uri == self.uri && frontmatter(text) != Some(self.frontmatter.clone()) {
            return Err(SkillError::Mismatch);
        }
        Ok(text.to_owned())
    }
}

/// El bloque YAML inicial, como JSON.
fn frontmatter(text: &str) -> Option<Value> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut lines = text.lines();
    if lines.next()?.trim_end() != "---" {
        return None;
    }
    let mut block = String::new();
    for line in lines {
        if line.trim_end() == "---" {
            return serde_yaml_ng::from_str(&block).ok();
        }
        block.push_str(line);
        block.push('\n');
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const TEXT: &str = "---\nname: revisar\ndescription: Revisa.\n---\n\nPasos.\n";

    fn digest(text: &str) -> String {
        let hex: String = Sha256::digest(text.as_bytes())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        format!("sha256:{hex}")
    }

    fn entry() -> Value {
        json!({
            "uri": "skill://revisar/SKILL.md",
            "frontmatter": {"name": "revisar", "description": "Revisa."},
            "resources": [{"uri": "skill://revisar/SKILL.md", "digest": digest(TEXT), "size": TEXT.len()}],
        })
    }

    #[test]
    fn verifies_size_digest_and_frontmatter() {
        let skill = SkillEntry::parse(&entry()).unwrap();
        let file = skill.file(None).unwrap();
        assert_eq!(skill.verify(file, TEXT.as_bytes()).unwrap(), TEXT);
        let altered = TEXT.replace("Pasos.", "Pasos!");
        assert_eq!(
            skill.verify(file, altered.as_bytes()),
            Err(SkillError::Mismatch)
        );
        assert_eq!(skill.verify(file, b"corto"), Err(SkillError::Mismatch));
        // Huella correcta, pero el encabezado dice otra cosa que la entrada.
        let mut other = entry();
        other["frontmatter"]["description"] = json!("Otra.");
        let other = SkillEntry::parse(&other).unwrap();
        assert_eq!(
            other.verify(other.file(None).unwrap(), TEXT.as_bytes()),
            Err(SkillError::Mismatch)
        );
    }

    #[test]
    fn only_listed_files_inside_the_skill_can_be_read() {
        let skill = SkillEntry::parse(&entry()).unwrap();
        assert!(skill.file(Some("SKILL.md")).is_ok());
        for outside in ["otro.md", "../secreto", "skill://ajena/SKILL.md"] {
            assert_eq!(skill.file(Some(outside)), Err(SkillError::Unlisted));
        }
    }

    #[test]
    fn a_changed_manifest_is_a_different_approval() {
        let before = SkillEntry::parse(&entry()).unwrap().manifest();
        let mut changed = entry();
        changed["resources"]
            .as_array_mut()
            .unwrap()
            .push(json!({"uri": "skill://revisar/extra.md", "digest": digest("x"), "size": 1}));
        assert_ne!(SkillEntry::parse(&changed).unwrap().manifest(), before);
    }

    #[test]
    fn rejects_entries_outside_the_specification() {
        let broken = |edit: fn(&mut Value)| {
            let mut value = entry();
            edit(&mut value);
            SkillEntry::parse(&value).unwrap_err()
        };
        assert_eq!(
            broken(|v| v["resources"] = json!("dynamic")),
            SkillError::Dynamic
        );
        assert_eq!(broken(|v| v["resources"] = json!([])), SkillError::Invalid);
        assert_eq!(
            broken(|v| v["frontmatter"]["name"] = json!("otra")),
            SkillError::Invalid
        );
        assert_eq!(
            broken(|v| v["resources"][0]["uri"] = json!("skill://ajena/SKILL.md")),
            SkillError::Invalid
        );
        assert_eq!(
            broken(|v| v["resources"][0]["size"] = json!(MAX_SKILL_BYTES + 1)),
            SkillError::Invalid
        );
    }
}
