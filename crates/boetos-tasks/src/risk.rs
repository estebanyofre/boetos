//! Reglas fijas que revisan cada acción con efectos en el nivel Automático
//! ([ADR-0031](../../../Docs/adr/0031-revisor-de-riesgos.md)).
//!
//! Solo endurecen: pueden pedir permiso o una segunda opinión, nunca quitar un pedido de
//! permiso. No son un aislamiento; un comando escrito para eludirlas puede hacerlo.

use crate::{Action, Effect, action_effect};

/// Por qué se frenó.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    Destroys,
    Permissions,
    SendsAway,
    NewDestination,
    Hidden,
    RunsLater,
}

impl Why {
    /// El motivo en palabras de la persona.
    pub fn text(self, english: bool) -> &'static str {
        let (es, en) = match self {
            Self::Destroys => (
                "Puede borrar o descartar mucho de una vez.",
                "It may delete or discard a lot at once.",
            ),
            Self::Permissions => (
                "Cambia permisos, capacidades o el sistema.",
                "It changes permissions, capabilities or the system.",
            ),
            Self::SendsAway => (
                "Envía datos fuera del equipo.",
                "It sends data off this computer.",
            ),
            Self::NewDestination => (
                "Usa una dirección que vino de contenido externo y que no nombraste.",
                "It uses an address that came from external content and that you did not mention.",
            ),
            Self::Hidden => ("Oculta lo que ejecuta.", "It hides what it runs."),
            Self::RunsLater => (
                "Escribe algo que después se ejecuta solo.",
                "It writes something that later runs on its own.",
            ),
        };
        if english { en } else { es }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Risk {
    Safe,
    /// No alcanza con las reglas: lo evalúa el revisor.
    Doubt,
    /// Pide permiso.
    Danger(Why),
}

/// Palabras de un comando en minúsculas, sin comillas y con los separadores aparte.
fn words(command: &str) -> Vec<String> {
    let mut spaced = command.to_lowercase();
    // Las comillas y el acento grave parten palabras para esconderlas.
    spaced.retain(|c| !matches!(c, '"' | '\'' | '`' | '^'));
    for separator in [";", "|", "&", "(", ")", "{", "}", ">"] {
        spaced = spaced.replace(separator, &format!(" {separator} "));
    }
    spaced.split_whitespace().map(str::to_owned).collect()
}

/// El nombre de un programa sin ruta ni extensión.
fn program(word: &str) -> &str {
    let name = word.rsplit(['/', '\\']).next().unwrap_or(word);
    name.strip_suffix(".exe").unwrap_or(name)
}

fn command_risk(command: &str) -> Risk {
    let words = words(command);
    let has = |list: &[&str]| words.iter().any(|w| list.contains(&program(w)));
    let flag = |list: &[&str]| words.iter().any(|w| list.contains(&w.as_str()));
    let starts = |prefix: &str| words.iter().any(|w| w.starts_with(prefix));
    let pair = |first: &str, rest: &[&str]| {
        words.iter().enumerate().any(|(at, w)| {
            program(w) == first && words[at + 1..].iter().any(|w| rest.contains(&w.as_str()))
        })
    };

    if has(&["iex", "invoke-expression", "eval", "certutil"])
        || starts("-enc")
        || command.to_lowercase().contains("frombase64string")
        || pair("base64", &["-d", "--decode"])
        || (flag(&["|"])
            && words.windows(2).any(|w| {
                w[0] == "|"
                    && matches!(
                        program(&w[1]),
                        "sh" | "bash" | "zsh" | "pwsh" | "powershell" | "cmd" | "python" | "node"
                    )
            }))
    {
        return Risk::Danger(Why::Hidden);
    }
    let recursive = flag(&["-r", "-rf", "-fr", "-recurse", "/s", "--recursive"])
        || starts("-rf")
        || starts("-rec");
    if (recursive && has(&["rm", "rmdir", "rd", "del", "erase", "remove-item", "ri"]))
        || has(&[
            "format",
            "mkfs",
            "diskpart",
            "dd",
            "shred",
            "clear-disk",
            "format-volume",
            "cipher",
        ])
        || pair(
            "git",
            &[
                "clean",
                "--hard",
                "--force",
                "--force-with-lease",
                "filter-branch",
            ],
        )
        || pair("git", &["checkout", "restore"]) && flag(&["."])
        || command.to_lowercase().contains("drop table")
        || command.to_lowercase().contains("drop database")
        || (has(&["find"]) && flag(&["-delete"]))
    {
        return Risk::Danger(Why::Destroys);
    }
    if has(&[
        "chmod",
        "chown",
        "icacls",
        "takeown",
        "set-acl",
        "setx",
        "reg",
        "regedit",
        "schtasks",
        "crontab",
        "sc",
        "netsh",
        "sudo",
        "runas",
        "set-executionpolicy",
        "new-service",
        "register-scheduledtask",
        "bcdedit",
        "launchctl",
        "systemctl",
    ]) || pair("net", &["user", "localgroup"])
    {
        return Risk::Danger(Why::Permissions);
    }
    let uploads = flag(&[
        "-d",
        "--data",
        "--data-binary",
        "--data-raw",
        "-f",
        "--form",
        "-t",
        "--upload-file",
        "--post-data",
        "--post-file",
        "-body",
        "-infile",
    ]) || words
        .windows(2)
        .any(|w| w[0] == "-method" && matches!(w[1].as_str(), "post" | "put" | "patch"));
    if (uploads
        && has(&[
            "curl",
            "wget",
            "iwr",
            "irm",
            "invoke-webrequest",
            "invoke-restmethod",
        ]))
        || has(&[
            "scp",
            "sftp",
            "ftp",
            "nc",
            "ncat",
            "telnet",
            "ssh",
            "rsync",
            "send-mailmessage",
        ])
        || pair("git", &["push"]) && starts("http")
        || pair("git", &["remote"]) && flag(&["add", "set-url"])
    {
        return Risk::Danger(Why::SendsAway);
    }
    // Lo corriente de un proyecto corre sin más; el resto pasa por el revisor.
    let simple = !words.iter().any(|w| {
        matches!(w.as_str(), ";" | "|" | "&" | "(" | ">" | "{")
            || w.contains('$')
            || w.contains('%')
    });
    let first = words.first().map(|w| program(w)).unwrap_or_default();
    let second = words.get(1).map(String::as_str).unwrap_or_default();
    let routine = match first {
        "cargo" => matches!(second, "build" | "test" | "check" | "clippy" | "fmt"),
        "npm" | "pnpm" | "yarn" => match second {
            "test" => true,
            "run" => words.get(2).is_some_and(|s| {
                ["build", "test", "check", "lint"]
                    .iter()
                    .any(|p| s.starts_with(p))
            }),
            _ => false,
        },
        "git" => matches!(
            second,
            "status" | "diff" | "log" | "show" | "add" | "commit" | "branch"
        ),
        "go" => matches!(second, "build" | "test" | "vet"),
        "dotnet" => matches!(second, "build" | "test"),
        "ls" | "dir" | "cat" | "type" | "pwd" | "echo" | "grep" | "rg" | "findstr"
        | "get-childitem" | "get-content" | "select-string" | "pytest" | "tsc" => true,
        _ => false,
    };
    if simple && routine {
        Risk::Safe
    } else {
        Risk::Doubt
    }
}

/// Direcciones (URL, correo o dominio de una URL) que aparecen en `text`.
fn destinations(text: &str) -> impl Iterator<Item = String> {
    text.split(|c: char| c.is_whitespace() || "\"'`<>()[]{},;|\\".contains(c))
        .filter_map(|word| {
            let word = word.trim_matches(['.', ':']).to_lowercase();
            if let Some((_, rest)) = word.split_once("://") {
                let host = rest.split(['/', '?', '#']).next()?.rsplit('@').next()?;
                (!host.is_empty()).then(|| host.to_owned())
            } else {
                let (user, host) = word.split_once('@')?;
                (!user.is_empty() && host.contains('.')).then_some(word.clone())
            }
        })
}

fn writes_something_that_runs(path: &str) -> bool {
    let path = path.replace('\\', "/").to_lowercase();
    let name = path.rsplit('/').next().unwrap_or_default();
    [".git/", ".github/workflows/", ".husky/", ".vscode/tasks"]
        .iter()
        .any(|part| path.starts_with(part) || path.contains(&format!("/{part}")))
        || matches!(
            name,
            "build.rs" | ".bashrc" | ".zshrc" | ".profile" | "profile.ps1"
        )
}

/// Revisa una acción. `asked` es lo que escribió la persona y `external` lo leído de afuera en
/// esta vuelta (páginas, archivos, resultados de herramientas); vacío si no se leyó nada.
pub fn assess(action: &Action, asked: &str, external: &str) -> Risk {
    let value = serde_json::to_value(action).unwrap_or_default();
    let name = value["action"].as_str().unwrap_or_default();
    if !matches!(action_effect(name), Effect::Write | Effect::Send) {
        return Risk::Safe;
    }
    let sent = value.to_string();
    if !external.is_empty() {
        let known: Vec<String> = destinations(asked).collect();
        let foreign: Vec<String> = destinations(external)
            .filter(|d| !known.contains(d))
            .collect();
        let used = sent.to_lowercase();
        if foreign.iter().any(|d| used.contains(d.as_str())) {
            return Risk::Danger(Why::NewDestination);
        }
    }
    // Con contenido externo ya leído, lo que las reglas no conocen no pasa solo.
    let unknown = if external.is_empty() {
        Risk::Safe
    } else {
        Risk::Doubt
    };
    match action {
        Action::RunCommand { command, .. } => command_risk(command),
        Action::WriteFile { path, .. } | Action::EditFile { path, .. } => {
            if writes_something_that_runs(path) {
                Risk::Danger(Why::RunsLater)
            } else {
                unknown
            }
        }
        Action::AddMcpServer { .. }
        | Action::SetMcpTool { enabled: true, .. }
        | Action::LoadMcpSkill { .. } => Risk::Danger(Why::Permissions),
        // La dirección del proveedor decide adónde van las conversaciones.
        Action::ChangeSetting { id, .. } if id.contains("url") || id.starts_with("provider") => {
            Risk::Danger(Why::SendsAway)
        }
        Action::RemoveMcpServer { .. } | Action::Forget { .. } => Risk::Doubt,
        Action::CallMcpTool { tool, .. } => {
            let tool = tool.to_lowercase();
            if ["delete", "remove", "drop", "purge", "destroy"]
                .iter()
                .any(|w| tool.contains(w))
            {
                Risk::Danger(Why::Destroys)
            } else if ["share", "permission", "grant", "invite"]
                .iter()
                .any(|w| tool.contains(w))
            {
                Risk::Danger(Why::Permissions)
            } else {
                Risk::Doubt
            }
        }
        Action::Schedule { .. }
        | Action::Hook { .. }
        | Action::SaveSkill { .. }
        | Action::CreateAgent { .. } => {
            // Quedan actuando después: si vienen de un texto ajeno, se miran.
            if external.is_empty() {
                Risk::Safe
            } else {
                Risk::Danger(Why::RunsLater)
            }
        }
        _ => unknown,
    }
}
