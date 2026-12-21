//! Archivos de los workflows: solo dentro de las rutas que la definición
//! declara en `permissions.fs`. Las rutas se canonicalizan antes de comparar,
//! así que ni `..` ni los enlaces simbólicos sacan a un nodo de su alcance.

use std::{
    fs,
    path::{Component, Path, PathBuf},
    time::UNIX_EPOCH,
};

use serde_json::{Value, json};

/// Tope de lectura y de escritura de un nodo.
const MAX_FILE_BYTES: u64 = 1024 * 1024;
/// Tope de entradas que devuelve `file.list`.
const MAX_ENTRIES: usize = 1000;

/// Carpetas permitidas, ya canonicalizadas.
pub(super) struct Roots {
    read: Vec<PathBuf>,
    write: Vec<PathBuf>,
}

/// Para qué se va a usar la ruta.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Access {
    Read,
    Write,
}

impl Roots {
    /// Canonicaliza las rutas declaradas; una que no existe no autoriza nada.
    pub(super) fn new(read: &[String], write: &[String]) -> Self {
        let canon = |list: &[String]| {
            list.iter()
                .filter_map(|path| fs::canonicalize(path).ok())
                .collect()
        };
        Self {
            read: canon(read),
            write: canon(write),
        }
    }

    /// Resuelve `raw` a una ruta canónica dentro del alcance pedido.
    ///
    /// Leer se permite en las carpetas de lectura y en las de escritura;
    /// escribir, solo en las de escritura. La ruta debe ser absoluta y sin
    /// `..`; si todavía no existe, su carpeta contenedora sí tiene que existir.
    ///
    /// # Errores
    /// Texto para la persona: la ruta es relativa, usa `..`, no existe su
    /// carpeta o queda fuera de lo declarado.
    pub(super) fn resolve(&self, raw: &str, access: Access) -> Result<PathBuf, String> {
        let path = Path::new(raw);
        if !path.is_absolute() {
            return Err(format!("«{raw}» no es una ruta absoluta"));
        }
        if path.components().any(|part| part == Component::ParentDir) {
            return Err(format!("«{raw}» usa «..», que no está permitido"));
        }
        let real = match fs::canonicalize(path) {
            Ok(real) => real,
            Err(_) => {
                let parent = path
                    .parent()
                    .ok_or_else(|| format!("«{raw}» no tiene carpeta contenedora"))?;
                let name = path
                    .file_name()
                    .ok_or_else(|| format!("«{raw}» no nombra un archivo"))?;
                fs::canonicalize(parent)
                    .map_err(|_| format!("la carpeta de «{raw}» no existe"))?
                    .join(name)
            }
        };
        let allowed = match access {
            Access::Write => self.write.iter().any(|root| real.starts_with(root)),
            Access::Read => self
                .read
                .iter()
                .chain(&self.write)
                .any(|root| real.starts_with(root)),
        };
        if allowed {
            Ok(real)
        } else {
            Err(format!(
                "«{raw}» queda fuera de las carpetas que el workflow declara en `permissions.fs`"
            ))
        }
    }
}

fn param<'a>(params: &'a Value, key: &str) -> Result<&'a str, String> {
    params
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("falta el parámetro de texto `{key}`"))
}

fn flag(params: &Value, key: &str) -> bool {
    params.get(key).and_then(Value::as_bool).unwrap_or(false)
}

fn io(error: &std::io::Error) -> String {
    format!(
        "no se pudo completar la operación de archivo: {}",
        error.kind()
    )
}

/// Ejecuta una operación `file.*`. Bloqueante: el llamador la corre fuera del
/// hilo del motor.
///
/// # Errores
/// Texto para la persona: ruta fuera de alcance, archivo demasiado grande o
/// falla del sistema de archivos.
pub(super) fn run(roots: &Roots, kind: &str, params: &Value) -> Result<Value, String> {
    match kind {
        "file.read" => {
            let path = roots.resolve(param(params, "path")?, Access::Read)?;
            let size = fs::metadata(&path).map_err(|e| io(&e))?.len();
            if size > MAX_FILE_BYTES {
                return Err(format!(
                    "el archivo pesa {size} bytes; el tope es {MAX_FILE_BYTES}"
                ));
            }
            let bytes = fs::read(&path).map_err(|e| io(&e))?;
            let text = String::from_utf8(bytes).map_err(|_| "el archivo no es texto UTF-8")?;
            Ok(json!({"text": text, "bytes": size}))
        }
        "file.write" | "file.append" => {
            let path = roots.resolve(param(params, "path")?, Access::Write)?;
            let text = param(params, "text")?;
            if text.len() as u64 > MAX_FILE_BYTES {
                return Err(format!("el texto supera el tope de {MAX_FILE_BYTES} bytes"));
            }
            if kind == "file.append" {
                use std::io::Write as _;
                let mut file = fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(&path)
                    .map_err(|e| io(&e))?;
                file.write_all(text.as_bytes()).map_err(|e| io(&e))?;
            } else {
                fs::write(&path, text).map_err(|e| io(&e))?;
            }
            Ok(json!({"bytes": text.len()}))
        }
        "file.list" => {
            let path = roots.resolve(param(params, "path")?, Access::Read)?;
            let mut entries = Vec::new();
            for entry in fs::read_dir(&path).map_err(|e| io(&e))? {
                let entry = entry.map_err(|e| io(&e))?;
                let meta = entry.metadata().map_err(|e| io(&e))?;
                entries.push(json!({
                    "name": entry.file_name().to_string_lossy(),
                    "is_dir": meta.is_dir(),
                    "size": meta.len(),
                }));
                if entries.len() > MAX_ENTRIES {
                    return Err(format!("la carpeta tiene más de {MAX_ENTRIES} entradas"));
                }
            }
            entries.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
            Ok(Value::Array(entries))
        }
        "file.exists" => {
            let path = roots.resolve(param(params, "path")?, Access::Read)?;
            Ok(Value::Bool(path.exists()))
        }
        "file.stat" => {
            let path = roots.resolve(param(params, "path")?, Access::Read)?;
            let meta = fs::metadata(&path).map_err(|e| io(&e))?;
            let modified = meta
                .modified()
                .ok()
                .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
                .map_or(0, |elapsed| elapsed.as_secs());
            Ok(json!({
                "size": meta.len(),
                "is_dir": meta.is_dir(),
                "is_file": meta.is_file(),
                "modified": modified,
            }))
        }
        "file.copy" | "file.move" => {
            let moving = kind == "file.move";
            let from = roots.resolve(
                param(params, "from")?,
                if moving { Access::Write } else { Access::Read },
            )?;
            let to = roots.resolve(param(params, "to")?, Access::Write)?;
            if to.exists() && !flag(params, "overwrite") {
                return Err(
                    "el destino ya existe (usá `overwrite: true` para reemplazarlo)".into(),
                );
            }
            if moving {
                if fs::rename(&from, &to).is_err() {
                    fs::copy(&from, &to).map_err(|e| io(&e))?;
                    fs::remove_file(&from).map_err(|e| io(&e))?;
                }
            } else {
                fs::copy(&from, &to).map_err(|e| io(&e))?;
            }
            Ok(json!({"to": to.to_string_lossy()}))
        }
        "file.delete" => {
            let path = roots.resolve(param(params, "path")?, Access::Write)?;
            let meta = fs::symlink_metadata(&path).map_err(|e| io(&e))?;
            if meta.is_dir() {
                fs::remove_dir(&path).map_err(|e| io(&e))?;
            } else {
                fs::remove_file(&path).map_err(|e| io(&e))?;
            }
            Ok(json!({"deleted": true}))
        }
        other => Err(format!("el motor no sabe ejecutar `{other}`")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("boetos-files-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn roots(read: &Path, write: &Path) -> Roots {
        Roots::new(
            &[read.to_string_lossy().into_owned()],
            &[write.to_string_lossy().into_owned()],
        )
    }

    #[test]
    fn paths_outside_the_declared_folders_and_dotdot_are_rejected() {
        let base = scratch("scope");
        let inside = base.join("dentro");
        let outside = base.join("fuera");
        fs::create_dir_all(&inside).unwrap();
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("secreto.txt"), "x").unwrap();
        let roots = roots(&inside, &inside);
        let secret = outside.join("secreto.txt");
        assert!(
            roots
                .resolve(secret.to_str().unwrap(), Access::Read)
                .is_err()
        );
        let sneaky = format!(
            "{}{}..{}fuera{}secreto.txt",
            inside.display(),
            std::path::MAIN_SEPARATOR,
            std::path::MAIN_SEPARATOR,
            std::path::MAIN_SEPARATOR
        );
        assert!(
            roots
                .resolve(&sneaky, Access::Read)
                .unwrap_err()
                .contains("..")
        );
        assert!(roots.resolve("relativa.txt", Access::Read).is_err());
        let ok = inside.join("nuevo.txt");
        assert!(roots.resolve(ok.to_str().unwrap(), Access::Write).is_ok());
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn a_link_cannot_escape_the_declared_folder() {
        let base = scratch("link");
        let inside = base.join("dentro");
        let outside = base.join("fuera");
        fs::create_dir_all(&inside).unwrap();
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("secreto.txt"), "x").unwrap();
        let link = inside.join("atajo");
        #[cfg(unix)]
        let made = std::os::unix::fs::symlink(&outside, &link).is_ok();
        #[cfg(windows)]
        let made = std::os::windows::fs::symlink_dir(&outside, &link).is_ok();
        if !made {
            // Sin permiso para crear enlaces (Windows sin modo desarrollador): no hay qué probar.
            let _ = fs::remove_dir_all(&base);
            return;
        }
        let roots = roots(&inside, &inside);
        let through = link.join("secreto.txt");
        assert!(
            roots
                .resolve(through.to_str().unwrap(), Access::Read)
                .is_err()
        );
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn write_needs_a_write_folder_but_read_accepts_either() {
        let base = scratch("modes");
        let reading = base.join("leer");
        let writing = base.join("escribir");
        fs::create_dir_all(&reading).unwrap();
        fs::create_dir_all(&writing).unwrap();
        let roots = roots(&reading, &writing);
        let in_reading = reading.join("a.txt");
        assert!(
            roots
                .resolve(in_reading.to_str().unwrap(), Access::Write)
                .is_err()
        );
        assert!(
            roots
                .resolve(in_reading.to_str().unwrap(), Access::Read)
                .is_ok()
        );
        let in_writing = writing.join("b.txt");
        assert!(
            roots
                .resolve(in_writing.to_str().unwrap(), Access::Read)
                .is_ok()
        );
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn every_operation_works_inside_the_folder() {
        let base = scratch("ops");
        let roots = roots(&base, &base);
        let file = base.join("a.txt");
        let a = file.to_str().unwrap();
        let copy = base.join("b.txt");
        let b = copy.to_str().unwrap();
        run(&roots, "file.write", &json!({"path": a, "text": "hola"})).unwrap();
        run(&roots, "file.append", &json!({"path": a, "text": " mundo"})).unwrap();
        assert_eq!(
            run(&roots, "file.read", &json!({"path": a})).unwrap()["text"],
            "hola mundo"
        );
        assert_eq!(
            run(&roots, "file.exists", &json!({"path": a})).unwrap(),
            true
        );
        assert_eq!(
            run(&roots, "file.stat", &json!({"path": a})).unwrap()["size"],
            10
        );
        run(&roots, "file.copy", &json!({"from": a, "to": b})).unwrap();
        assert!(
            run(&roots, "file.copy", &json!({"from": a, "to": b})).is_err(),
            "no pisa sin overwrite"
        );
        let listed = run(
            &roots,
            "file.list",
            &json!({"path": base.to_str().unwrap()}),
        )
        .unwrap();
        assert_eq!(listed.as_array().unwrap().len(), 2);
        let moved = base.join("c.txt");
        run(
            &roots,
            "file.move",
            &json!({"from": b, "to": moved.to_str().unwrap()}),
        )
        .unwrap();
        assert!(!copy.exists() && moved.exists());
        run(&roots, "file.delete", &json!({"path": a})).unwrap();
        assert_eq!(
            run(&roots, "file.exists", &json!({"path": a})).unwrap(),
            false
        );
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn a_file_over_the_cap_is_not_read() {
        let base = scratch("cap");
        let roots = roots(&base, &base);
        let big = base.join("grande.txt");
        fs::write(&big, vec![b'x'; (MAX_FILE_BYTES + 1) as usize]).unwrap();
        let error = run(&roots, "file.read", &json!({"path": big.to_str().unwrap()})).unwrap_err();
        assert!(error.contains("tope"), "{error}");
        let _ = fs::remove_dir_all(&base);
    }
}
