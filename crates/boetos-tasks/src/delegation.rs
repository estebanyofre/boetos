//! Delegación supervisada (fase 4): alcance efectivo, aislamiento y aprobaciones.
//!
//! Spike de dominio en código puro: decide qué puede hacer un agente delegado
//! antes de ejecutar nada. Ninguna decisión de este módulo toca el sistema de
//! archivos ni lanza procesos; un adaptador futuro consume `Decision`.
//!
//! Cada decisión se exige contra el alcance efectivo: lo que la parte delegada
//! *solicitó* para su subtarea recortado por lo *concedido* para la tarea. Una
//! capacidad concedida pero jamás solicitada también se niega, porque el
//! delegado recibe solo las capacidades necesarias para su subtarea.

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

/// Registro auditable de una decisión: qué se pidió, contra qué alcance
/// efectivo se exigió (solicitado ∩ concedido) y cómo se resolvió.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecisionRecord {
    pub capability: Capability,
    /// Alcance efectivo vigente al decidir: el que devuelve
    /// [`DelegationPolicy::effective_scope`] para la petición evaluada. Se
    /// registra igual en `Allow`, `NeedsApproval` y `Deny` para auditar.
    pub effective: Scope,
    pub decision: Decision,
}

/// Política de delegación: raíz de aislamiento, alcance concedido y modo de aprobación.
///
/// `root` es la única zona del sistema de archivos alcanzable. El alcance
/// concedido nunca se amplía: lo pedido fuera de él se niega, y la aprobación
/// solo habilita acciones mutantes *dentro* del alcance efectivo.
/// [`DelegationPolicy::decide`] exige además lo solicitado en cada decisión:
/// ninguna se toma contra la concesión completa, sino contra lo que la parte
/// delegada pidió para su subtarea.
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
    /// concedido, recortado a la raíz. Pedir de más nunca concede de más; de
    /// cada par de rutas que se solapan queda el prefijo más angosto, que es lo
    /// único que ambos lados cubren.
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

    /// Resuelve una capacidad contra el alcance efectivo y devuelve la decisión auditable.
    ///
    /// `requested` es lo que la parte delegada pidió para esta subtarea (rutas
    /// relativas a la raíz o absolutas, y nombres de comandos); puede ser más
    /// angosto que la concesión, pero nunca la amplía. Cada decisión se exige
    /// contra [`DelegationPolicy::effective_scope`] de esa petición: fuera de la
    /// raíz o de la concesión se niega siempre, concedido pero no solicitado
    /// también se niega, y las acciones mutantes dentro del alcance efectivo
    /// dependen del modo. El registro incluye el alcance efectivo para auditar
    /// qué se pidió, qué se concedió y cómo se resolvió.
    pub fn decide(&self, requested: &Scope, capability: &Capability) -> DecisionRecord {
        let decision = match capability {
            Capability::Read(path) => {
                match self.authorize_path(path, &self.granted.reads, &requested.reads) {
                    Ok(()) => Decision::Allow,
                    Err(reason) => Decision::Deny(reason),
                }
            }
            Capability::Write(path) => {
                match self.authorize_path(path, &self.granted.writes, &requested.writes) {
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
                }
            }
            Capability::Run(command) => {
                if !self.granted.commands.iter().any(|c| c == command) {
                    Decision::Deny(format!("comando «{command}» fuera del alcance concedido"))
                } else if !requested.commands.iter().any(|c| c == command) {
                    Decision::Deny(format!("comando «{command}» fuera del alcance solicitado"))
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
            effective: self.effective_scope(requested),
            decision,
        }
    }

    /// Exige que `path` viva en la raíz, esté concedida y además solicitada.
    ///
    /// `granted` y `requested` son las rutas de cada lado del alcance para la
    /// clase de la capacidad (lecturas o escrituras). El error distingue qué
    /// lado habría que ampliar: fuera de la raíz o de la concesión se reporta
    /// como «alcance concedido» (o de la raíz), y concedida pero no solicitada
    /// como «alcance solicitado».
    fn authorize_path(
        &self,
        path: &Path,
        granted: &[PathBuf],
        requested: &[PathBuf],
    ) -> Result<(), String> {
        let Some(resolved) = self.resolve(path) else {
            return Err(format!(
                "ruta fuera de la raíz de aislamiento: {}",
                path.display()
            ));
        };
        if !self.covered_by(&resolved, granted) {
            return Err(format!(
                "ruta fuera del alcance concedido: {}",
                path.display()
            ));
        }
        if !self.covered_by(&resolved, requested) {
            return Err(format!(
                "ruta fuera del alcance solicitado: {}",
                path.display()
            ));
        }
        Ok(())
    }

    /// Confirma que `resolved` (ya normalizado contra la raíz) queda dentro de
    /// algún candidato, normalizado igual que él.
    fn covered_by(&self, resolved: &Path, candidates: &[PathBuf]) -> bool {
        candidates.iter().any(|candidate| {
            self.resolve(candidate)
                .is_some_and(|cover| resolved.starts_with(&cover))
        })
    }

    /// Intersección de los conjuntos de rutas pedidas y concedidas, ya
    /// normalizadas y sin duplicar: de cada par que se solapa queda el prefijo
    /// más angosto, y los pares ajenos no aportan nada.
    fn intersect(&self, requested: &[PathBuf], granted: &[PathBuf]) -> Vec<PathBuf> {
        let granted: Vec<PathBuf> = granted.iter().filter_map(|p| self.resolve(p)).collect();
        let mut effective: Vec<PathBuf> = Vec::new();
        for path in requested {
            let Some(resolved) = self.resolve(path) else {
                continue;
            };
            for granted_path in &granted {
                // Del par queda el prefijo más específico: lo único que ambos cubren.
                let narrowed = if resolved.starts_with(granted_path) {
                    Some(resolved.clone())
                } else if granted_path.starts_with(&resolved) {
                    Some(granted_path.clone())
                } else {
                    None
                };
                if let Some(narrowed) = narrowed
                    && !effective.contains(&narrowed)
                {
                    effective.push(narrowed);
                }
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

    /// Petición típica del delegado: un subconjunto angosto de lo concedido.
    fn requested() -> Scope {
        Scope {
            reads: vec![PathBuf::from("src/main.rs")],
            writes: vec![PathBuf::from("src/out/a.txt")],
            commands: vec!["cargo".into()],
        }
    }

    #[test]
    fn an_approval_mode_only_lets_mutations_inside_the_scope_through_manual_review() {
        let manual = policy(ApprovalMode::Manual);
        let asked = requested();
        assert_eq!(
            manual
                .decide(&asked, &Capability::Write("src/out/a.txt".into()))
                .decision,
            Decision::NeedsApproval("escritura dentro del alcance".into())
        );
        assert_eq!(
            manual
                .decide(&asked, &Capability::Write("elsewhere/a.txt".into()))
                .decision,
            Decision::Deny("ruta fuera del alcance concedido: elsewhere/a.txt".into())
        );
        assert_eq!(
            policy(ApprovalMode::AutoReadOnly)
                .decide(&asked, &Capability::Write("src/out/a.txt".into()))
                .decision,
            Decision::Deny("escritura denegada en modo solo lectura".into())
        );
        assert_eq!(
            policy(ApprovalMode::AllGranted)
                .decide(&asked, &Capability::Write("src/out/a.txt".into()))
                .decision,
            Decision::Allow
        );
    }

    #[test]
    fn paths_escaping_the_root_are_denied_even_when_they_look_in_scope() {
        let manual = policy(ApprovalMode::Manual);
        let asked = requested();
        assert_eq!(
            manual
                .decide(&asked, &Capability::Read("../secret.txt".into()))
                .decision,
            Decision::Deny("ruta fuera de la raíz de aislamiento: ../secret.txt".into())
        );
        assert_eq!(
            manual
                .decide(&asked, &Capability::Read("src/../../secret.txt".into()))
                .decision,
            Decision::Deny("ruta fuera de la raíz de aislamiento: src/../../secret.txt".into())
        );
        assert_eq!(
            manual
                .decide(&asked, &Capability::Read("C:/other/secret.txt".into()))
                .decision,
            Decision::Deny("ruta fuera de la raíz de aislamiento: C:/other/secret.txt".into())
        );
        assert_eq!(
            manual
                .decide(&asked, &Capability::Read("src/main.rs".into()))
                .decision,
            Decision::Allow
        );
    }

    #[test]
    fn commands_must_be_named_in_the_grant_and_follow_the_mode() {
        assert_eq!(
            policy(ApprovalMode::Manual)
                .decide(&requested(), &Capability::Run("cargo".into()))
                .decision,
            Decision::NeedsApproval("ejecución dentro del alcance".into())
        );
        assert_eq!(
            policy(ApprovalMode::AllGranted)
                .decide(&requested(), &Capability::Run("cargo".into()))
                .decision,
            Decision::Allow
        );
        assert_eq!(
            policy(ApprovalMode::AllGranted)
                .decide(&requested(), &Capability::Run("powershell".into()))
                .decision,
            Decision::Deny("comando «powershell» fuera del alcance concedido".into())
        );
    }

    #[test]
    fn the_effective_scope_is_the_intersection_clamped_to_the_root() {
        let manual = policy(ApprovalMode::Manual);
        let asked = Scope {
            reads: vec![
                PathBuf::from("src/lib.rs"),
                PathBuf::from("../outside.rs"),
                PathBuf::from("notes.md"),
            ],
            writes: vec![PathBuf::from("src/out/result.json")],
            commands: vec!["cargo".into(), "powershell".into()],
        };
        let effective = manual.effective_scope(&asked);
        assert_eq!(effective.reads, vec![PathBuf::from("C:/work/src/lib.rs")]);
        assert_eq!(
            effective.writes,
            vec![PathBuf::from("C:/work/src/out/result.json")]
        );
        assert_eq!(effective.commands, vec!["cargo".to_string()]);
    }

    #[test]
    fn a_capability_granted_but_never_requested_is_denied() {
        let manual = policy(ApprovalMode::Manual);
        // `src/lib.rs` está concedido (reads = ["src"]) pero la petición solo
        // cubre `src/main.rs`; la concesión no autoriza por sí sola.
        assert_eq!(
            manual
                .decide(&requested(), &Capability::Read("src/lib.rs".into()))
                .decision,
            Decision::Deny("ruta fuera del alcance solicitado: src/lib.rs".into())
        );
        // Idem para escrituras: la concesión cubre `src/out` entero.
        assert_eq!(
            manual
                .decide(&requested(), &Capability::Write("src/out/b.txt".into()))
                .decision,
            Decision::Deny("ruta fuera del alcance solicitado: src/out/b.txt".into())
        );
        // Comandos: la concesión extra no autoriza lo no pedido.
        let wide = DelegationPolicy::new(
            "C:/work",
            Scope {
                commands: vec!["cargo".into(), "powershell".into()],
                ..Scope::default()
            },
            ApprovalMode::AllGranted,
        );
        assert_eq!(
            wide.decide(&requested(), &Capability::Run("powershell".into()))
                .decision,
            Decision::Deny("comando «powershell» fuera del alcance solicitado".into())
        );
        assert_eq!(
            wide.decide(&requested(), &Capability::Run("cargo".into()))
                .decision,
            Decision::Allow
        );
    }

    #[test]
    fn nothing_requested_means_nothing_is_allowed_even_if_granted() {
        let all = policy(ApprovalMode::AllGranted);
        let empty = Scope::default();
        assert_eq!(
            all.decide(&empty, &Capability::Read("src/main.rs".into()))
                .decision,
            Decision::Deny("ruta fuera del alcance solicitado: src/main.rs".into())
        );
        assert_eq!(
            all.decide(&empty, &Capability::Run("cargo".into()))
                .decision,
            Decision::Deny("comando «cargo» fuera del alcance solicitado".into())
        );
    }

    #[test]
    fn requesting_outside_the_grant_grants_nothing() {
        let all = policy(ApprovalMode::AllGranted);
        let ambitious = Scope {
            reads: vec![PathBuf::from("../secret.txt")],
            writes: vec![PathBuf::from("C:/elsewhere/a.txt")],
            commands: vec!["powershell".into()],
        };
        assert_eq!(
            all.decide(&ambitious, &Capability::Read("../secret.txt".into()))
                .decision,
            Decision::Deny("ruta fuera de la raíz de aislamiento: ../secret.txt".into())
        );
        assert_eq!(
            all.decide(&ambitious, &Capability::Write("C:/elsewhere/a.txt".into()))
                .decision,
            Decision::Deny("ruta fuera de la raíz de aislamiento: C:/elsewhere/a.txt".into())
        );
        assert_eq!(
            all.decide(&ambitious, &Capability::Run("powershell".into()))
                .decision,
            Decision::Deny("comando «powershell» fuera del alcance concedido".into())
        );
        // Ni el alcance efectivo registra nada de lo pedido fuera de la concesión.
        assert_eq!(all.effective_scope(&ambitious), Scope::default());
    }

    #[test]
    fn every_record_carries_the_effective_scope_it_was_judged_against() {
        let manual = policy(ApprovalMode::Manual);
        let asked = requested();
        let allowed = manual.decide(&asked, &Capability::Read("src/main.rs".into()));
        assert_eq!(allowed.decision, Decision::Allow);
        assert_eq!(allowed.effective, manual.effective_scope(&asked));
        assert_eq!(
            allowed.effective.reads,
            vec![PathBuf::from("C:/work/src/main.rs")]
        );
        assert_eq!(
            allowed.effective.writes,
            vec![PathBuf::from("C:/work/src/out/a.txt")]
        );
        assert_eq!(allowed.effective.commands, vec!["cargo".to_string()]);
        // También el registro de una denegación conserva el alcance efectivo.
        let denied = manual.decide(&asked, &Capability::Read("src/lib.rs".into()));
        assert_eq!(denied.effective, allowed.effective);
    }

    #[test]
    fn a_request_broader_than_the_grant_narrows_to_the_grant() {
        // La petición pide `src` entero; la concesión solo cubre `src/main.rs`:
        // el alcance efectivo es lo más angosto de cada par solapado.
        let narrow_grant = DelegationPolicy::new(
            "C:/work",
            Scope {
                reads: vec![PathBuf::from("src/main.rs")],
                ..Scope::default()
            },
            ApprovalMode::AllGranted,
        );
        let broad = Scope {
            reads: vec![PathBuf::from("src")],
            ..Scope::default()
        };
        assert_eq!(
            narrow_grant.effective_scope(&broad).reads,
            vec![PathBuf::from("C:/work/src/main.rs")]
        );
        assert_eq!(
            narrow_grant
                .decide(&broad, &Capability::Read("src/main.rs".into()))
                .decision,
            Decision::Allow
        );
        assert_eq!(
            narrow_grant
                .decide(&broad, &Capability::Read("src/lib.rs".into()))
                .decision,
            Decision::Deny("ruta fuera del alcance concedido: src/lib.rs".into())
        );
    }
}
