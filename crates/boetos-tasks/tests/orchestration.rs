use boetos_tasks::{
    AgentDraft, AgentRole, Origin, RepositoryError, RunSource, RunState, SqliteRepository,
    StepKind, TriggerDraft, TriggerKind,
};

async fn repo() -> (SqliteRepository, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let repo = SqliteRepository::open(dir.path().join("t.sqlite"))
        .await
        .unwrap();
    (repo, dir)
}

fn draft(name: &str) -> AgentDraft {
    AgentDraft {
        name: name.into(),
        system_prompt: "Hacé X".into(),
        model: String::new(),
        max_steps: 6,
        can_delegate: false,
    }
}

#[tokio::test]
async fn there_is_exactly_one_main_agent_and_it_cannot_be_deleted() {
    let (repo, _d) = repo().await;
    let a = repo
        .ensure_main_agent("Boetos".into(), "p".into(), 1)
        .await
        .unwrap();
    let b = repo
        .ensure_main_agent("Otro".into(), "q".into(), 2)
        .await
        .unwrap();
    assert_eq!(
        (a.id.as_str(), a.role, a.can_delegate),
        (b.id.as_str(), AgentRole::Main, true)
    );
    assert_eq!(b.name, "Boetos");
    assert!(matches!(
        repo.delete_agent(a.id.clone()).await,
        Err(RepositoryError::InvalidInput)
    ));
    let edited = repo
        .update_agent(
            a.id.clone(),
            AgentDraft {
                can_delegate: false,
                ..draft("Jefe")
            },
            3,
        )
        .await
        .unwrap();
    assert!(edited.can_delegate, "el principal siempre delega");
    assert_eq!(edited.name, "Jefe");
}

#[tokio::test]
async fn sub_agents_have_unique_names_and_cascade_on_delete() {
    let (repo, _d) = repo().await;
    let main = repo
        .ensure_main_agent("Boetos".into(), "p".into(), 1)
        .await
        .unwrap();
    let sub = repo.create_agent(draft("Investigador"), 2).await.unwrap();
    assert!(matches!(
        repo.create_agent(draft("investigador"), 3).await,
        Err(RepositoryError::RequestConflict)
    ));
    assert!(matches!(
        repo.create_agent(
            AgentDraft {
                max_steps: 0,
                ..draft("x")
            },
            3
        )
        .await,
        Err(RepositoryError::InvalidInput)
    ));
    assert!(matches!(
        repo.update_agent(main.id.clone(), draft("INVESTIGADOR"), 4)
            .await,
        Err(RepositoryError::RequestConflict)
    ));
    let run = repo
        .create_run(
            sub.id.clone(),
            None,
            RunSource::Delegate,
            "buscar".into(),
            5,
        )
        .await
        .unwrap();
    repo.delete_agent(sub.id).await.unwrap();
    assert!(matches!(
        repo.run(run.id).await,
        Err(RepositoryError::NotFound)
    ));
    assert_eq!(repo.agents().await.unwrap().len(), 1);
}

#[tokio::test]
async fn a_run_has_an_observable_lifecycle_and_the_first_close_wins() {
    let (repo, _d) = repo().await;
    let main = repo
        .ensure_main_agent("Boetos".into(), "p".into(), 1)
        .await
        .unwrap();
    let run = repo
        .create_run(main.id, None, RunSource::Chat, "hola".into(), 10)
        .await
        .unwrap();
    assert_eq!(run.state, RunState::Queued);
    assert!(repo.start_run(run.id.clone(), 11).await.unwrap());
    assert!(!repo.start_run(run.id.clone(), 12).await.unwrap());
    assert!(
        repo.append_run_step(run.id.clone(), StepKind::Model, "pienso".into(), 12)
            .await
            .unwrap()
    );
    assert!(
        repo.append_run_step(run.id.clone(), StepKind::Action, "{}".into(), 13)
            .await
            .unwrap()
    );
    let done = repo
        .finish_run(
            run.id.clone(),
            RunState::Completed,
            Some("ok".into()),
            None,
            14,
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        (done.state, done.steps, done.result.as_deref()),
        (RunState::Completed, 1, Some("ok"))
    );
    assert!(
        repo.finish_run(run.id.clone(), RunState::Failed, None, Some("x".into()), 15)
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        !repo
            .append_run_step(run.id.clone(), StepKind::Note, "tarde".into(), 16)
            .await
            .unwrap()
    );
    let steps = repo.run_steps(run.id.clone()).await.unwrap();
    assert_eq!(
        steps
            .iter()
            .map(|s| (s.ordinal, s.kind))
            .collect::<Vec<_>>(),
        [(1, StepKind::Model), (2, StepKind::Action)]
    );
    assert!(matches!(
        repo.finish_run(run.id, RunState::Running, None, None, 17)
            .await,
        Err(RepositoryError::InvalidInput)
    ));
}

#[tokio::test]
async fn live_runs_are_failed_after_a_restart_and_listed_first() {
    let (repo, _d) = repo().await;
    let main = repo
        .ensure_main_agent("Boetos".into(), "p".into(), 1)
        .await
        .unwrap();
    let old = repo
        .create_run(main.id.clone(), None, RunSource::Chat, "a".into(), 10)
        .await
        .unwrap();
    repo.finish_run(old.id.clone(), RunState::Completed, None, None, 11)
        .await
        .unwrap();
    let live = repo
        .create_run(main.id.clone(), None, RunSource::Hook, "b".into(), 12)
        .await
        .unwrap();
    assert_eq!(repo.runs(10).await.unwrap()[0].id, live.id);
    assert_eq!(repo.fail_interrupted_runs(20).await.unwrap(), 1);
    let failed = repo.run(live.id).await.unwrap();
    assert_eq!(
        (failed.state, failed.error.as_deref()),
        (RunState::Failed, Some("interrupted"))
    );
    assert!(matches!(
        repo.create_run(main.id, None, RunSource::Chat, "  ".into(), 1)
            .await,
        Err(RepositoryError::InvalidInput)
    ));
}

fn schedule(name: &str, cron: &str) -> TriggerDraft {
    TriggerDraft {
        kind: TriggerKind::Schedule,
        name: name.into(),
        agent_id: None,
        prompt: "resumí".into(),
        cron: Some(cron.into()),
        event: None,
    }
}

#[tokio::test]
async fn agent_triggers_wait_for_approval_and_schedules_fire_once_per_cron_tick() {
    let (repo, _d) = repo().await;
    repo.ensure_main_agent("Boetos".into(), "p".into(), 1)
        .await
        .unwrap();
    let mine = repo
        .create_trigger(schedule("mío", "* * * * *"), Origin::User, 100)
        .await
        .unwrap();
    let theirs = repo
        .create_trigger(schedule("suyo", "* * * * *"), Origin::Agent, 100)
        .await
        .unwrap();
    assert!(mine.approved && !theirs.approved);
    // Cada minuto en punto: desde el segundo 100 el próximo es el 120.
    assert_eq!(mine.next_run_at, Some(120));
    assert!(repo.claim_due_schedules(119).await.unwrap().is_empty());
    let due = repo.claim_due_schedules(120).await.unwrap();
    assert_eq!(
        due.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(),
        ["mío"]
    );
    assert!(
        repo.claim_due_schedules(121).await.unwrap().is_empty(),
        "no se dispara dos veces"
    );
    repo.set_trigger(theirs.id.clone(), true, true, 200)
        .await
        .unwrap();
    assert_eq!(repo.claim_due_schedules(240).await.unwrap().len(), 2);
    repo.set_trigger(theirs.id, false, false, 300)
        .await
        .unwrap();
    assert!(
        repo.claim_due_schedules(10_000)
            .await
            .unwrap()
            .iter()
            .all(|t| t.name == "mío")
    );
    assert!(matches!(
        repo.create_trigger(schedule("rápido", "*/5 * * * * *"), Origin::User, 1)
            .await,
        Err(RepositoryError::InvalidInput)
    ));
    for bad in ["", "no es cron", "61 * * * *", "* * * *"] {
        assert!(
            matches!(
                repo.create_trigger(schedule("malo", bad), Origin::User, 1)
                    .await,
                Err(RepositoryError::InvalidInput)
            ),
            "{bad}"
        );
    }
}

#[tokio::test]
async fn hooks_only_fire_for_their_event_when_approved() {
    let (repo, _d) = repo().await;
    repo.ensure_main_agent("Boetos".into(), "p".into(), 1)
        .await
        .unwrap();
    let hook = |name: &str, event: &str| TriggerDraft {
        kind: TriggerKind::Hook,
        name: name.into(),
        agent_id: None,
        prompt: "analizá".into(),
        cron: None,
        event: Some(event.into()),
    };
    repo.create_trigger(hook("falla", "run_failed"), Origin::User, 1)
        .await
        .unwrap();
    repo.create_trigger(hook("fin", "run_completed"), Origin::User, 1)
        .await
        .unwrap();
    let pending = repo
        .create_trigger(hook("falla2", "run_failed"), Origin::Agent, 1)
        .await
        .unwrap();
    let hit = repo.claim_hooks("run_failed".into(), 5).await.unwrap();
    assert_eq!(
        hit.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(),
        ["falla"]
    );
    repo.delete_trigger(pending.id).await.unwrap();
    assert_eq!(repo.triggers().await.unwrap().len(), 2);
}

#[tokio::test]
async fn agent_skills_need_approval_before_they_reach_any_context() {
    let (repo, _d) = repo().await;
    let mine = repo
        .propose_skill("Mía".into(), "haz esto".into(), Origin::User, 1)
        .await
        .unwrap();
    let theirs = repo
        .propose_skill("Suya".into(), "haz aquello".into(), Origin::Agent, 1)
        .await
        .unwrap();
    assert_eq!(repo.skills().await.unwrap().len(), 2);
    let approved: Vec<_> = repo
        .approved_skills()
        .await
        .unwrap()
        .into_iter()
        .map(|s| s.id)
        .collect();
    assert_eq!(approved, [mine]);
    repo.approve_skill(theirs).await.unwrap();
    assert_eq!(repo.approved_skills().await.unwrap().len(), 2);
    assert!(matches!(
        repo.propose_skill(" ".into(), "x".into(), Origin::Agent, 1)
            .await,
        Err(RepositoryError::InvalidInput)
    ));
}

#[tokio::test]
async fn an_agent_corrects_its_skill_by_name_but_never_the_persons() {
    use boetos_tasks::SavedSkill;
    let (repo, _d) = repo().await;
    let save = |name: &str, text: &str| repo.save_agent_skill(name.into(), text.into(), 2);
    let first = save("Correo", "v1").await.unwrap();
    assert!(matches!(first, SavedSkill::Created(_)));
    repo.approve_skill(first.id().into()).await.unwrap();
    assert_eq!(
        save("correo ", "v1").await.unwrap(),
        SavedSkill::Unchanged(first.id().into())
    );
    assert_eq!(repo.approved_skills().await.unwrap().len(), 1);
    assert_eq!(
        save("CORREO", "v2").await.unwrap(),
        SavedSkill::Updated(first.id().into())
    );
    let skills = repo.skills().await.unwrap();
    assert_eq!(
        (skills.len(), skills[0].instructions.as_str()),
        (1, "v2"),
        "se modifica, no se duplica"
    );
    assert!(
        !skills[0].approved,
        "un texto nuevo no hereda la aprobación"
    );
    assert!(matches!(
        save("Correo", " ").await,
        Err(RepositoryError::InvalidInput)
    ));
    repo.propose_skill("Mía".into(), "original".into(), Origin::User, 1)
        .await
        .unwrap();
    assert!(matches!(
        save("mía", "otra").await,
        Err(RepositoryError::RequestConflict)
    ));
}

#[tokio::test]
async fn projects_are_unique_and_take_their_jobs_with_them() {
    use boetos_tasks::{CliState, CliTool};
    let (repo, _d) = repo().await;
    let p = repo
        .create_project(" Mi app ".into(), "C:/work/app".into(), 1)
        .await
        .unwrap();
    assert_eq!(p.name, "Mi app");
    assert!(matches!(
        repo.create_project("mi APP".into(), "C:/otro".into(), 2)
            .await,
        Err(RepositoryError::RequestConflict)
    ));
    assert!(matches!(
        repo.create_project("otra".into(), "C:/work/app".into(), 2)
            .await,
        Err(RepositoryError::RequestConflict)
    ));
    assert!(matches!(
        repo.create_project("  ".into(), "C:/x".into(), 2).await,
        Err(RepositoryError::InvalidInput)
    ));
    let job = repo
        .create_cli_job(
            p.id.clone(),
            CliTool::Claude,
            "arreglá el bug".into(),
            Origin::User,
            3,
        )
        .await
        .unwrap();
    assert_eq!(job.state, CliState::Queued);
    repo.delete_project(p.id).await.unwrap();
    assert!(matches!(
        repo.cli_job(job.id).await,
        Err(RepositoryError::NotFound)
    ));
}

#[tokio::test]
async fn cli_jobs_proposed_by_agents_need_approval_and_keep_only_the_output_tail() {
    use boetos_tasks::{CliState, CliTool, MAX_CLI_OUTPUT_CHARS};
    let (repo, _d) = repo().await;
    let p = repo
        .create_project("app".into(), "C:/work/app".into(), 1)
        .await
        .unwrap();
    let job = repo
        .create_cli_job(
            p.id.clone(),
            CliTool::Codex,
            "hacé x".into(),
            Origin::Agent,
            10,
        )
        .await
        .unwrap();
    assert_eq!(job.state, CliState::Pending);
    assert!(
        !repo.start_cli_job(job.id.clone(), 11).await.unwrap(),
        "sin aprobar no arranca"
    );
    repo.approve_cli_job(job.id.clone()).await.unwrap();
    assert!(matches!(
        repo.approve_cli_job(job.id.clone()).await,
        Err(RepositoryError::NotFound)
    ));
    assert!(repo.start_cli_job(job.id.clone(), 12).await.unwrap());
    let big = "x".repeat(MAX_CLI_OUTPUT_CHARS);
    assert!(
        repo.append_cli_output(job.id.clone(), big, 13)
            .await
            .unwrap()
    );
    assert!(
        repo.append_cli_output(job.id.clone(), "FIN".into(), 14)
            .await
            .unwrap()
    );
    let current = repo.cli_job(job.id.clone()).await.unwrap();
    assert_eq!(current.output.chars().count(), MAX_CLI_OUTPUT_CHARS);
    assert!(current.output.ends_with("FIN"));
    // Silencio: se marca una sola vez y la salida nueva levanta el aviso.
    assert!(
        repo.mark_stalled_cli_jobs(300, 200)
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(repo.mark_stalled_cli_jobs(300, 400).await.unwrap().len(), 1);
    assert!(
        repo.mark_stalled_cli_jobs(300, 500)
            .await
            .unwrap()
            .is_empty()
    );
    repo.append_cli_output(job.id.clone(), "!".into(), 501)
        .await
        .unwrap();
    assert!(!repo.cli_job(job.id.clone()).await.unwrap().stalled);
    let done = repo
        .finish_cli_job(job.id.clone(), CliState::Failed, Some(2), 600)
        .await
        .unwrap()
        .unwrap();
    assert_eq!((done.state, done.exit_code), (CliState::Failed, Some(2)));
    assert!(
        repo.finish_cli_job(job.id.clone(), CliState::Completed, Some(0), 601)
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        !repo
            .append_cli_output(job.id, "tarde".into(), 602)
            .await
            .unwrap()
    );
}

#[tokio::test]
async fn running_cli_jobs_fail_after_a_restart() {
    use boetos_tasks::{CliState, CliTool};
    let (repo, _d) = repo().await;
    let p = repo
        .create_project("app".into(), "C:/work/app".into(), 1)
        .await
        .unwrap();
    let a = repo
        .create_cli_job(p.id.clone(), CliTool::OpenCode, "a".into(), Origin::User, 1)
        .await
        .unwrap();
    let b = repo
        .create_cli_job(
            p.id.clone(),
            CliTool::OpenCode,
            "b".into(),
            Origin::Agent,
            1,
        )
        .await
        .unwrap();
    repo.start_cli_job(a.id.clone(), 2).await.unwrap();
    assert_eq!(repo.fail_interrupted_cli_jobs(9).await.unwrap(), 1);
    assert_eq!(repo.cli_job(a.id).await.unwrap().state, CliState::Failed);
    assert_eq!(
        repo.cli_job(b.id).await.unwrap().state,
        CliState::Pending,
        "lo pendiente espera a la persona"
    );
    assert!(matches!(
        repo.create_cli_job("nada".into(), CliTool::Codex, "x".into(), Origin::User, 1)
            .await,
        Err(RepositoryError::NotFound)
    ));
}
