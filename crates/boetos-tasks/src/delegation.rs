//! Delegación supervisada (fase 4): alcance efectivo, aislamiento y aprobaciones.
//!
//! Spike de dominio en código puro: decide qué puede hacer un agente delegado
//! antes de ejecutar nada. Ninguna decisión de este módulo toca el sistema de
//! archivos ni lanza procesos; un adaptador futuro consume `Decision`.
//!
//! Cada decisión se exige contra el alcance efectivo: lo que la parte delegada
//! *solicitó* para su subtarea recortado por lo *concedido* para la tarea. Una
//! capacidad concedida pero jamás solicitada también se niega, porque el
//! delegado recibe solo las capacidades necesarias para su subtarea. La
//! construcción de la política falla cerrada: una raíz vacía o relativa, o una
//! concesión con entradas vacías, se rechaza antes de poder decidir nada.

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
///
/// Las entradas de ruta pueden ser relativas a la raíz de aislamiento o
/// absolutas; una entrada vacía no cubre nada (no equivale a pedir la raíz).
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

/// Por qué no pudo construirse la política: falla cerrada antes de que una
/// raíz o una concesión inválidas amplíen el alcance en silencio.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PolicyError {
    /// La raíz de aislamiento quedó vacía tras normalizarse (vacía de origen, o
    /// un exceso de `..` la vació).
    EmptyRoot,
    /// La raíz normalizada no es absoluta: dependería del directorio de
    /// trabajo del proceso y no aísla nada.
    RelativeRoot(PathBuf),
    /// La concesión contiene una ruta vacía, que cubriría la raíz entera.
    EmptyPath,
    /// La concesión contiene un comando vacío o solo espacios.
    EmptyCommand,
}

impl std::fmt::Display for PolicyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::EmptyRoot => write!(f, "la raíz de aislamiento quedó vacía"),
            Self::RelativeRoot(root) => {
                write!(
                    f,
                    "la raíz de aislamiento «{}» no es absoluta",
                    root.display()
                )
            }
            Self::EmptyPath => write!(f, "la concesión contiene una ruta vacía"),
            Self::EmptyCommand => {
                write!(f, "la concesión contiene un comando vacío o solo espacios")
            }
        }
    }
}

impl std::error::Error for PolicyError {}

/// Política de delegación: raíz de aislamiento, alcance concedido y modo de aprobación.
///
/// `root` es la única zona del sistema de archivos alcanzable y se valida al
/// construir: debe normalizarse a una ruta absoluta no vacía. El alcance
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
    /// Crea la política validando su raíz de aislamiento y su concesión.
    ///
    /// `root` (relativo o absoluto) debe normalizarse a una ruta absoluta y no
    /// vacía: una raíz relativa dependería del directorio del proceso y una
    /// vacía haría pasar cualquier ruta, así que se rechazan con `EmptyRoot` o
    /// `RelativeRoot`. La concesión no admite rutas vacías (`EmptyPath`, que
    /// cubrirían la raíz entera) ni comandos que queden vacíos al recortar
    /// espacios (`EmptyCommand`). Ante cualquier entrada inválida devuelve el
    /// error y no construye la política.
    pub fn new(
        root: impl Into<PathBuf>,
        granted: Scope,
        mode: ApprovalMode,
    ) -> Result<Self, PolicyError> {
        let granted = validate_grant(granted)?;
        let root = normalize_absolute(&root.into());
        if root.as_os_str().is_empty() {
            return Err(PolicyError::EmptyRoot);
        }
        if !root.is_absolute() {
            return Err(PolicyError::RelativeRoot(root));
        }
        Ok(Self {
            root,
            granted,
            mode,
        })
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
                .filter(|command| {
                    !command.trim().is_empty() && self.granted.commands.contains(command)
                })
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
    /// dependen del modo. Un comando que queda vacío al recortar espacios se
    /// niega sin excepción, venga de una concesión o de una petición; el
    /// recorte solo define vacío, no normaliza nombres. El registro incluye el
    /// alcance efectivo para auditar qué se pidió, qué se concedió y cómo se
    /// resolvió.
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
                if command.trim().is_empty() {
                    Decision::Deny("comando vacío fuera del alcance efectivo".into())
                } else if !self.granted.commands.iter().any(|c| c == command) {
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
    /// algún candidato, normalizado igual que él. Los candidatos que `resolve`
    /// rechaza (vacíos o fuera de la raíz) no cubren nada.
    fn covered_by(&self, resolved: &Path, candidates: &[PathBuf]) -> bool {
        candidates.iter().any(|candidate| {
            self.resolve(candidate)
                .is_some_and(|cover| resolved.starts_with(&cover))
        })
    }

    /// Intersección de los conjuntos de rutas pedidas y concedidas, ya
    /// normalizadas y sin duplicar: de cada par que se solapa queda el prefijo
    /// más angosto, y los pares ajenos no aportan nada. Las entradas que
    /// `resolve` rechaza (vacías o fuera de la raíz) no piden ni conceden nada.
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

    /// Resuelve `path` de forma léxica contra la raíz; `None` si escapa de ella
    /// o si está vacía.
    ///
    /// Una ruta de acción vacía no nombra ningún archivo y se rechaza aunque
    /// ambos lados del alcance cubran la raíz: si no,
    /// `Capability::Read(PathBuf::new())` resolvería contra la raíz misma y
    /// dejaría leerla entera.
    fn resolve(&self, path: &Path) -> Option<PathBuf> {
        if path.as_os_str().is_empty() {
            return None;
        }
        let joined = if path.is_absolute() {
            path.to_path_buf()
        } else {
            self.root.join(path)
        };
        let normalized = normalize_absolute(&joined);
        normalized.starts_with(&self.root).then_some(normalized)
    }
}

/// Valida la concesión al construir la política: ninguna entrada vacía.
///
/// Una ruta vacía en `reads` o `writes` resolvería contra la raíz y la
/// concedería entera; un comando que queda vacío al recortar espacios no
/// nombra nada (el recorte solo define vacío, no normaliza nombres). Devuelve
/// la concesión intacta si es admisible.
fn validate_grant(granted: Scope) -> Result<Scope, PolicyError> {
    let empty_path = granted
        .reads
        .iter()
        .chain(granted.writes.iter())
        .any(|path| path.as_os_str().is_empty());
    if empty_path {
        return Err(PolicyError::EmptyPath);
    }
    if granted
        .commands
        .iter()
        .any(|command| command.trim().is_empty())
    {
        return Err(PolicyError::EmptyCommand);
    }
    Ok(granted)
}

/// Normaliza una ruta resolviendo `.` y `..` sin tocar el disco.
///
/// Los `..` que se pasan del inicio de una ruta relativa la dejan vacía: quien
/// llama debe tratar ese resultado como inválido y fallar cerrado. Sobre la
/// raíz de un volumen (`/`, `C:\`) `pop` no tiene efecto y la raíz se conserva.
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

    /// Raíz de aislamiento absoluta en cualquier plataforma. No se toca disco:
    /// la política es puramente léxica, solo se usa para que la ruta exista
    /// como absoluta tanto en Windows como en Unix.
    fn root() -> PathBuf {
        std::env::temp_dir().join("boetos-delegation")
    }

    /// Ruta absoluta garantizada fuera de [`root`]: hermana de la raíz bajo el
    /// mismo directorio temporal.
    fn outside() -> PathBuf {
        std::env::temp_dir().join("boetos-delegation-outside/secret.txt")
    }

    fn policy(mode: ApprovalMode) -> DelegationPolicy {
        DelegationPolicy::new(
            root(),
            Scope {
                reads: vec![PathBuf::from("src")],
                writes: vec![PathBuf::from("src/out")],
                commands: vec!["cargo".into()],
            },
            mode,
        )
        .expect("la raíz y la concesión de prueba son válidas")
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
            manual.decide(&asked, &Capability::Read(outside())).decision,
            Decision::Deny(format!(
                "ruta fuera de la raíz de aislamiento: {}",
                outside().display()
            ))
        );
        assert_eq!(
            manual
                .decide(&asked, &Capability::Read("src/main.rs".into()))
                .decision,
            Decision::Allow
        );
    }

    #[test]
    fn absolute_paths_inside_the_root_behave_like_relative_ones() {
        let all = policy(ApprovalMode::AllGranted);
        let asked = requested();
        // Absoluta dentro de la raíz y del alcance: igual que la relativa.
        assert_eq!(
            all.decide(&asked, &Capability::Read(root().join("src/main.rs")))
                .decision,
            Decision::Allow
        );
        // Absoluta dentro de la raíz pero fuera del alcance solicitado: el
        // motivo conserva la ruta tal como se pidió, ahora absoluta.
        assert_eq!(
            all.decide(&asked, &Capability::Read(root().join("src/lib.rs")))
                .decision,
            Decision::Deny(format!(
                "ruta fuera del alcance solicitado: {}",
                root().join("src/lib.rs").display()
            ))
        );
        // Absoluta fuera de la raíz: se niega por aislamiento en ambas familias.
        assert_eq!(
            all.decide(&asked, &Capability::Read(outside())).decision,
            Decision::Deny(format!(
                "ruta fuera de la raíz de aislamiento: {}",
                outside().display()
            ))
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
        assert_eq!(effective.reads, vec![root().join("src/lib.rs")]);
        assert_eq!(effective.writes, vec![root().join("src/out/result.json")]);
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
            root(),
            Scope {
                commands: vec!["cargo".into(), "powershell".into()],
                ..Scope::default()
            },
            ApprovalMode::AllGranted,
        )
        .expect("la concesión de prueba es válida");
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
            writes: vec![outside()],
            commands: vec!["powershell".into()],
        };
        assert_eq!(
            all.decide(&ambitious, &Capability::Read("../secret.txt".into()))
                .decision,
            Decision::Deny("ruta fuera de la raíz de aislamiento: ../secret.txt".into())
        );
        assert_eq!(
            all.decide(&ambitious, &Capability::Write(outside()))
                .decision,
            Decision::Deny(format!(
                "ruta fuera de la raíz de aislamiento: {}",
                outside().display()
            ))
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
        assert_eq!(allowed.effective.reads, vec![root().join("src/main.rs")]);
        assert_eq!(allowed.effective.writes, vec![root().join("src/out/a.txt")]);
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
            root(),
            Scope {
                reads: vec![PathBuf::from("src/main.rs")],
                ..Scope::default()
            },
            ApprovalMode::AllGranted,
        )
        .expect("la concesión de prueba es válida");
        let broad = Scope {
            reads: vec![PathBuf::from("src")],
            ..Scope::default()
        };
        assert_eq!(
            narrow_grant.effective_scope(&broad).reads,
            vec![root().join("src/main.rs")]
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

    #[test]
    fn an_empty_or_relative_root_fails_closed() {
        // Vacía de origen.
        assert_eq!(
            DelegationPolicy::new("", Scope::default(), ApprovalMode::AllGranted).unwrap_err(),
            PolicyError::EmptyRoot
        );
        // Vacía tras normalizar: los `..` se pasan del inicio de una relativa.
        // Antes el `pop` quedaba «work» en silencio; ahora se rechaza.
        assert_eq!(
            DelegationPolicy::new("src/../..", Scope::default(), ApprovalMode::AllGranted)
                .unwrap_err(),
            PolicyError::EmptyRoot
        );
        // Relativa de origen.
        assert_eq!(
            DelegationPolicy::new("../work", Scope::default(), ApprovalMode::AllGranted)
                .unwrap_err(),
            PolicyError::RelativeRoot(PathBuf::from("work"))
        );
        // «C:/work» solo es absoluta en Windows: en Unix es relativa y debe
        // rechazarse en vez de usarse como raíz rota.
        let windowsish =
            DelegationPolicy::new("C:/work", Scope::default(), ApprovalMode::AllGranted);
        if cfg!(windows) {
            assert!(windowsish.is_ok());
        } else {
            assert_eq!(
                windowsish.unwrap_err(),
                PolicyError::RelativeRoot(PathBuf::from("C:/work"))
            );
        }
    }

    #[test]
    fn a_grant_with_empty_entries_is_rejected() {
        let empty_read = Scope {
            reads: vec![PathBuf::from("")],
            ..Scope::default()
        };
        assert_eq!(
            DelegationPolicy::new(root(), empty_read, ApprovalMode::AllGranted).unwrap_err(),
            PolicyError::EmptyPath
        );
        let empty_write = Scope {
            writes: vec![PathBuf::from("")],
            ..Scope::default()
        };
        assert_eq!(
            DelegationPolicy::new(root(), empty_write, ApprovalMode::AllGranted).unwrap_err(),
            PolicyError::EmptyPath
        );
        let empty_command = Scope {
            commands: vec![String::new()],
            ..Scope::default()
        };
        assert_eq!(
            DelegationPolicy::new(root(), empty_command, ApprovalMode::AllGranted).unwrap_err(),
            PolicyError::EmptyCommand
        );
    }

    #[test]
    fn an_empty_action_path_is_denied_even_when_both_sides_cover_the_root() {
        // Concesión y petición de la raíz entera («.»): la ruta de acción
        // vacía no nombra nada y no puede usarse para leer la raíz.
        let grant_root = Scope {
            reads: vec![PathBuf::from(".")],
            writes: vec![PathBuf::from(".")],
            commands: vec!["cargo".into()],
        };
        let all = DelegationPolicy::new(root(), grant_root.clone(), ApprovalMode::AllGranted)
            .expect("la concesión de prueba es válida");
        assert_eq!(
            all.decide(&grant_root, &Capability::Read(PathBuf::new()))
                .decision,
            Decision::Deny("ruta fuera de la raíz de aislamiento: ".into())
        );
        assert_eq!(
            all.decide(&grant_root, &Capability::Write(PathBuf::new()))
                .decision,
            Decision::Deny("ruta fuera de la raíz de aislamiento: ".into())
        );
    }

    #[test]
    fn a_whitespace_only_command_is_rejected_like_an_empty_one() {
        // La concesión tampoco admite comandos que quedan vacíos al recortar.
        let blank_grant = Scope {
            commands: vec!["   ".into()],
            ..Scope::default()
        };
        assert_eq!(
            DelegationPolicy::new(root(), blank_grant, ApprovalMode::AllGranted).unwrap_err(),
            PolicyError::EmptyCommand
        );
        // Y una capacidad con nombre solo espacios se niega como vacía.
        let manual = policy(ApprovalMode::Manual);
        let blank_ask = Scope {
            commands: vec!["  ".into()],
            ..requested()
        };
        assert_eq!(
            manual
                .decide(&blank_ask, &Capability::Run("  ".into()))
                .decision,
            Decision::Deny("comando vacío fuera del alcance efectivo".into())
        );
        // El recorte solo define «vacío»: los nombres se comparan exactos.
        assert_eq!(
            manual
                .decide(&requested(), &Capability::Run(" cargo ".into()))
                .decision,
            Decision::Deny("comando « cargo » fuera del alcance concedido".into())
        );
    }

    #[test]
    fn an_empty_requested_path_covers_nothing() {
        let all = policy(ApprovalMode::AllGranted);
        // Pedir «» no equivale a pedir la raíz entera: no cubre nada.
        let sneaky = Scope {
            reads: vec![PathBuf::from("")],
            ..Scope::default()
        };
        assert_eq!(
            all.decide(&sneaky, &Capability::Read("src/main.rs".into()))
                .decision,
            Decision::Deny("ruta fuera del alcance solicitado: src/main.rs".into())
        );
        assert_eq!(all.effective_scope(&sneaky), Scope::default());
    }

    #[test]
    fn an_empty_command_is_denied_whatever_the_grant_or_the_request_say() {
        let asked = Scope {
            commands: vec![String::new()],
            ..requested()
        };
        // Ni en modo todo-concedido: el nombre vacío no ejerce nada.
        assert_eq!(
            policy(ApprovalMode::AllGranted)
                .decide(&asked, &Capability::Run(String::new()))
                .decision,
            Decision::Deny("comando vacío fuera del alcance efectivo".into())
        );
        assert_eq!(
            policy(ApprovalMode::Manual)
                .decide(&asked, &Capability::Run(String::new()))
                .decision,
            Decision::Deny("comando vacío fuera del alcance efectivo".into())
        );
        // Tampoco el alcance efectivo registra un comando vacío.
        assert_eq!(
            policy(ApprovalMode::Manual)
                .effective_scope(&asked)
                .commands,
            Vec::<String>::new()
        );
    }
}
