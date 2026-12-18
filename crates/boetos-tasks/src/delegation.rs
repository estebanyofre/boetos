//! Delegación supervisada (fase 4): alcance efectivo, aislamiento y aprobaciones.
//!
//! Spike de dominio en código puro: decide qué puede hacer un agente delegado
//! antes de ejecutar nada. Ninguna decisión de este módulo toca el sistema de
//! archivos ni lanza procesos; un adaptador futuro consume `Decision`.

use std::path::{Component, Path, PathBuf};

/// Una capacidad concreta que el agente delegado pide ejercer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Capability {
    /// Leer un archivo (ruta relativa a la raíz de aislamiento o absoluta).
    Read(PathBuf),
    /// Escribir un archivo.
    Write(PathBuf),
    /// Ejecutar un comando por nombre (sin argumentos: el adaptador los valida).
    Run(String),
}

/// Alcance declarado: rutas y comandos que una parte está dispuesta a cubrir.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Scope {
    pub reads: Vec<PathBuf>,
    pub writes: Vec<PathBuf>,
    pub commands: Vec<String>,
}

/// Quién aprueba las acciones que modifican algo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApprovalMode {
    /// Solo lectura automática; escribir o ejecutar se niega.
    AutoReadOnly,
    /// Las acciones mutantes dentro del alcance piden aprobación humana.
    Manual,
    /// Todo lo que está dentro del alcance se permite sin pedir aprobación.
    AllGranted,
}

/// Resultado de evaluar una capacidad contra la política vigente.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    /// La capacidad puede ejercerse ya.
    Allow,
    /// Está dentro del alcance, pero requiere aprobación explícita.
    NeedsApproval(String),
    /// Fuera del alcance o del aislamiento: no se concede ni con aprobación.
    Deny(String),
}

/// Registro auditable de una decisión: qué se pidió y cómo se resolvió.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecisionRecord {
    pub capability: Capability,
    pub decision: Decision,
}

/// Política de delegación: raíz de aislamiento, alcance concedido y modo de aprobación.
///
/// `root` es la única zona del sistema de archivos alcanzable. El alcance
/// concedido nunca se amplía: lo pedido fuera de él se niega, y la aprobación
/// solo habilita acciones mutantes *dentro* del alcance efectivo.
#[derive(Debug, Clone)]
pub struct DelegationPolicy {
    root: PathBuf,
    granted: Scope,
    mode: ApprovalMode,
}

impl DelegationPolicy {
    /// Crea la política con su raíz de aislamiento ya normalizada.
    pub fn new(root: impl Into<PathBuf>, granted: Scope, mode: ApprovalMode) -> Self {
        Self {
            root: normalize_absolute(&root.into()),
            granted,
            mode,
        }
    }

    /// Alcance que realmente puede ejercerse: intersección de lo pedido con lo
    /// concedido, recortado a la raíz. Pedir de más nunca concede de más.
    pub fn effective_scope(&self, requested: &Scope) -> Scope {
        Scope {
            reads: self.intersect(&requested.reads, &self.granted.reads),
            writes: self.intersect(&requested.writes, &self.granted.writes),
            commands: requested
                .commands
                .iter()
                .filter(|command| self.granted.commands.contains(command))
                .cloned()
                .collect(),
        }
    }

    /// Resuelve una capacidad y devuelve la decisión auditable.
    ///
    /// Falla en `Deny` si la ruta escapa de la raíz o no está en el alcance
    /// concedido; las acciones mutantes en alcance dependen del modo.
    pub fn decide(&self, capability: &Capability) -> DecisionRecord {
        let decision = match capability {
            Capability::Read(path) => match self.classify(path, &self.granted.reads) {
                Ok(()) => Decision::Allow,
                Err(reason) => Decision::Deny(reason),
            },
            Capability::Write(path) => match self.classify(path, &self.granted.writes) {
                Ok(()) => match self.mode {
                    ApprovalMode::AutoReadOnly => {
                        Decision::Deny("escritura denegada en modo solo lectura".into())
                    }
                    ApprovalMode::Manual => {
                        Decision::NeedsApproval("escritura dentro del alcance".into())
                    }
                    ApprovalMode::AllGranted => Decision::Allow,
                },
                Err(reason) => Decision::Deny(reason),
            },
            Capability::Run(command) => {
                if !self.granted.commands.iter().any(|c| c == command) {
                    Decision::Deny(format!("comando «{command}» fuera del alcance concedido"))
                } else {
                    match self.mode {
                        ApprovalMode::AutoReadOnly => {
                            Decision::Deny("ejecución denegada en modo solo lectura".into())
                        }
                        ApprovalMode::Manual => {
                            Decision::NeedsApproval("ejecución dentro del alcance".into())
                        }
                        ApprovalMode::AllGranted => Decision::Allow,
                    }
                }
            }
        };
        DecisionRecord {
            capability: capability.clone(),
            decision,
        }
    }

    /// Normaliza `path` contra la raíz y confirma que está dentro del alcance.
    fn classify(&self, path: &Path, allowed: &[PathBuf]) -> Result<(), String> {
        let Some(resolved) = self.resolve(path) else {
            return Err(format!(
                "ruta fuera de la raíz de aislamiento: {}",
                path.display()
            ));
        };
        let inside = allowed.iter().any(|candidate| {
            self.resolve(candidate)
                .is_some_and(|granted| resolved.starts_with(&granted))
        });
        if inside {
            Ok(())
        } else {
            Err(format!(
                "ruta fuera del alcance concedido: {}",
                path.display()
            ))
        }
    }

    /// Intersección de rutas pedidas y concedidas, ya normalizadas y sin duplicar.
    fn intersect(&self, requested: &[PathBuf], granted: &[PathBuf]) -> Vec<PathBuf> {
        let granted: Vec<PathBuf> = granted.iter().filter_map(|p| self.resolve(p)).collect();
        let mut effective: Vec<PathBuf> = Vec::new();
        for path in requested {
            if let Some(resolved) = self.resolve(path)
                && granted.iter().any(|g| resolved.starts_with(g))
                && !effective.contains(&resolved)
            {
                effective.push(resolved);
            }
        }
        effective
    }

    /// Resuelve `path` de forma léxica contra la raíz; `None` si escapa de ella.
    fn resolve(&self, path: &Path) -> Option<PathBuf> {
        let joined = if path.is_absolute() {
            path.to_path_buf()
        } else {
            self.root.join(path)
        };
        let normalized = normalize_absolute(&joined);
        normalized.starts_with(&self.root).then_some(normalized)
    }
}

/// Normaliza una ruta absoluta resolviendo `.` y `..` sin tocar el disco.
fn normalize_absolute(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn policy(mode: ApprovalMode) -> DelegationPolicy {
        DelegationPolicy::new(
            "C:/work",
            Scope {
                reads: vec![PathBuf::from("src")],
                writes: vec![PathBuf::from("src/out")],
                commands: vec!["cargo".into()],
            },
            mode,
        )
    }

    #[test]
    fn an_approval_mode_only_lets_mutations_inside_the_scope_through_manual_review() {
        let manual = policy(ApprovalMode::Manual);
        assert_eq!(
            manual
                .decide(&Capability::Write("src/out/a.txt".into()))
                .decision,
            Decision::NeedsApproval("escritura dentro del alcance".into())
        );
        assert_eq!(
            manual
                .decide(&Capability::Write("elsewhere/a.txt".into()))
                .decision,
            Decision::Deny("ruta fuera del alcance concedido: elsewhere/a.txt".into())
        );
        assert_eq!(
            policy(ApprovalMode::AutoReadOnly)
                .decide(&Capability::Write("src/out/a.txt".into()))
                .decision,
            Decision::Deny("escritura denegada en modo solo lectura".into())
        );
        assert_eq!(
            policy(ApprovalMode::AllGranted)
                .decide(&Capability::Write("src/out/a.txt".into()))
                .decision,
            Decision::Allow
        );
    }

    #[test]
    fn paths_escaping_the_root_are_denied_even_when_they_look_in_scope() {
        let manual = policy(ApprovalMode::Manual);
        assert_eq!(
            manual
                .decide(&Capability::Read("../secret.txt".into()))
                .decision,
            Decision::Deny("ruta fuera de la raíz de aislamiento: ../secret.txt".into())
        );
        assert_eq!(
            manual
                .decide(&Capability::Read("src/../../secret.txt".into()))
                .decision,
            Decision::Deny("ruta fuera de la raíz de aislamiento: src/../../secret.txt".into())
        );
        assert_eq!(
            manual
                .decide(&Capability::Read("C:/other/secret.txt".into()))
                .decision,
            Decision::Deny("ruta fuera de la raíz de aislamiento: C:/other/secret.txt".into())
        );
        assert_eq!(
            manual
                .decide(&Capability::Read("src/main.rs".into()))
                .decision,
            Decision::Allow
        );
    }

    #[test]
    fn commands_must_be_named_in_the_grant_and_follow_the_mode() {
        assert_eq!(
            policy(ApprovalMode::Manual)
                .decide(&Capability::Run("cargo".into()))
                .decision,
            Decision::NeedsApproval("ejecución dentro del alcance".into())
        );
        assert_eq!(
            policy(ApprovalMode::AllGranted)
                .decide(&Capability::Run("cargo".into()))
                .decision,
            Decision::Allow
        );
        assert_eq!(
            policy(ApprovalMode::AllGranted)
                .decide(&Capability::Run("powershell".into()))
                .decision,
            Decision::Deny("comando «powershell» fuera del alcance concedido".into())
        );
    }

    #[test]
    fn the_effective_scope_is_the_intersection_clamped_to_the_root() {
        let manual = policy(ApprovalMode::Manual);
        let requested = Scope {
            reads: vec![
                PathBuf::from("src/lib.rs"),
                PathBuf::from("../outside.rs"),
                PathBuf::from("notes.md"),
            ],
            writes: vec![PathBuf::from("src/out/result.json")],
            commands: vec!["cargo".into(), "powershell".into()],
        };
        let effective = manual.effective_scope(&requested);
        assert_eq!(effective.reads, vec![PathBuf::from("C:/work/src/lib.rs")]);
        assert_eq!(
            effective.writes,
            vec![PathBuf::from("C:/work/src/out/result.json")]
        );
        assert_eq!(effective.commands, vec!["cargo".to_string()]);
    }
}
