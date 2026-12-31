use super::*;

struct Fixture {
    project: tempfile::TempDir,
    data: tempfile::TempDir,
    copies: FileCopies,
}

fn fixture(limits: CopyLimits) -> Fixture {
    let project = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    fs::create_dir(project.path().join("src")).unwrap();
    fs::create_dir(project.path().join(".git")).unwrap();
    fs::write(project.path().join("src/a.txt"), "uno\ndos\n").unwrap();
    fs::write(project.path().join("src/b.txt"), "be\n").unwrap();
    fs::write(project.path().join(".git/HEAD"), "ref").unwrap();
    let copies = FileCopies::open(data.path().to_owned(), limits).unwrap();
    Fixture {
        project,
        data,
        copies,
    }
}

impl Fixture {
    fn root(&self) -> &Path {
        self.project.path()
    }

    fn read(&self, path: &str) -> Option<String> {
        fs::read_to_string(self.root().join(path)).ok()
    }

    fn write(&self, path: &str, content: &str) {
        let ticket = self.copies.begin_file("chat", self.root(), path).unwrap();
        let full = self.root().join(path);
        fs::create_dir_all(full.parent().unwrap()).unwrap();
        fs::write(full, content).unwrap();
        self.copies.finish(ticket.unwrap()).unwrap();
    }

    fn command(&self, act: impl FnOnce(&Path)) -> usize {
        let ticket = self.copies.begin_tree("chat", self.root()).unwrap();
        act(self.root());
        self.copies.finish(ticket).unwrap()
    }

    fn announced(&self) -> String {
        let blocks = self.copies.announce("chat");
        assert_eq!(blocks.len(), 1, "{blocks:?}");
        let json = blocks[0].lines().nth(1).unwrap();
        let block: serde_json::Value = serde_json::from_str(json).unwrap();
        block["id"].as_str().unwrap().to_owned()
    }

    fn undo(&self, id: &str, on: OnConflict) -> Restore {
        self.copies.restore(id, false, on).unwrap()
    }
}

#[test]
fn undo_and_redo_restore_edited_created_and_deleted_things() {
    let f = fixture(CopyLimits::default());
    f.write("src/a.txt", "primero");
    f.write("src/a.txt", "segundo");
    f.write("nueva/honda/c.txt", "ce");
    f.command(|root| {
        fs::remove_file(root.join("src/b.txt")).unwrap();
        fs::write(root.join(".git/HEAD"), "otra").unwrap();
    });
    let id = f.announced();
    let set = f.copies.view(&id).unwrap();
    let files: Vec<_> = set
        .files
        .iter()
        .map(|file| (file.path.as_str(), file.change))
        .collect();
    assert_eq!(
        files,
        [
            ("nueva", ChangeKind::Created),
            ("nueva/honda", ChangeKind::Created),
            ("nueva/honda/c.txt", ChangeKind::Created),
            ("src/a.txt", ChangeKind::Modified),
            ("src/b.txt", ChangeKind::Deleted),
        ]
    );
    assert!(set.command);

    let done = f.undo(&id, OnConflict::Ask);
    assert!(done.conflicts.is_empty() && done.failed.is_empty());
    assert_eq!(done.set.state, SetState::Undone);
    assert_eq!(f.read("src/a.txt").unwrap(), "uno\ndos\n");
    assert_eq!(f.read("src/b.txt").unwrap(), "be\n");
    assert!(!f.root().join("nueva").exists());
    assert_eq!(f.read(".git/HEAD").unwrap(), "otra");

    let again = f.copies.restore(&id, true, OnConflict::Ask).unwrap();
    assert_eq!(again.set.state, SetState::Applied);
    assert_eq!(f.read("src/a.txt").unwrap(), "segundo");
    assert_eq!(f.read("nueva/honda/c.txt").unwrap(), "ce");
    assert!(f.read("src/b.txt").is_none());
}

#[test]
fn a_rename_is_undone() {
    let f = fixture(CopyLimits::default());
    f.command(|root| fs::rename(root.join("src"), root.join("fuente")).unwrap());
    let id = f.announced();
    assert!(f.undo(&id, OnConflict::Ask).failed.is_empty());
    assert_eq!(f.read("src/a.txt").unwrap(), "uno\ndos\n");
    assert!(!f.root().join("fuente").exists());
}

#[test]
fn what_the_person_changed_afterwards_is_not_overwritten_without_asking() {
    let f = fixture(CopyLimits::default());
    f.write("src/a.txt", "agente");
    f.write("src/b.txt", "agente");
    let id = f.announced();
    fs::write(f.root().join("src/a.txt"), "persona").unwrap();

    let asked = f.undo(&id, OnConflict::Ask);
    assert_eq!(asked.conflicts, ["src/a.txt"]);
    assert_eq!(asked.set.state, SetState::Applied);
    assert_eq!(f.read("src/b.txt").unwrap(), "agente");

    f.undo(&id, OnConflict::Keep);
    assert_eq!(f.read("src/a.txt").unwrap(), "persona");
    assert_eq!(f.read("src/b.txt").unwrap(), "be\n");

    f.undo(&id, OnConflict::Overwrite);
    assert_eq!(f.read("src/a.txt").unwrap(), "uno\ndos\n");
}

#[test]
fn a_change_between_two_writes_of_the_agent_is_also_a_conflict() {
    let f = fixture(CopyLimits::default());
    f.write("src/a.txt", "agente");
    fs::write(f.root().join("src/a.txt"), "persona").unwrap();
    f.write("src/a.txt", "agente otra vez");
    let id = f.announced();
    assert_eq!(f.undo(&id, OnConflict::Ask).conflicts, ["src/a.txt"]);
}

#[test]
fn each_answer_has_its_own_set() {
    let f = fixture(CopyLimits::default());
    f.write("src/a.txt", "1");
    let first = f.announced();
    assert!(f.copies.announce("chat").is_empty());
    f.write("src/a.txt", "2");
    let second = f.announced();
    assert_ne!(first, second);
    f.undo(&second, OnConflict::Ask);
    assert_eq!(f.read("src/a.txt").unwrap(), "1");
}

#[test]
fn an_interrupted_restore_is_completed_by_repeating_it() {
    let f = fixture(CopyLimits::default());
    f.write("src/a.txt", "x");
    f.write("src/b.txt", "y");
    let id = f.announced();
    // Como si se hubiera cerrado después de restaurar el primero.
    let mut set = f.copies.load(&id).unwrap();
    set.state = SetState::Undoing;
    put_json(&f.copies.set_path(&id), &set).unwrap();
    fs::write(f.root().join("src/a.txt"), "uno\ndos\n").unwrap();

    let reopened = FileCopies::open(f.data.path().to_owned(), CopyLimits::default()).unwrap();
    assert_eq!(reopened.view(&id).unwrap().state, SetState::Undoing);
    let done = reopened.restore(&id, false, OnConflict::Ask).unwrap();
    assert!(done.conflicts.is_empty());
    assert_eq!(done.set.state, SetState::Undone);
    assert_eq!(f.read("src/b.txt").unwrap(), "be\n");
}

#[test]
fn a_change_cut_before_it_was_recorded_is_recovered() {
    let f = fixture(CopyLimits::default());
    let _ticket = f.copies.begin_tree("chat", f.root()).unwrap();
    fs::remove_file(f.root().join("src/a.txt")).unwrap();
    let reopened = FileCopies::open(f.data.path().to_owned(), CopyLimits::default()).unwrap();
    let id = reopened.announce("chat")[0].clone();
    assert!(id.contains("src/a.txt"), "{id}");
}

#[test]
fn what_does_not_fit_is_reported_and_old_sets_expire() {
    let f = fixture(CopyLimits {
        max_file_bytes: 10,
        ..CopyLimits::default()
    });
    fs::write(f.root().join("grande.bin"), [7; 20]).unwrap();
    assert_eq!(f.copies.uncovered(f.root()), 1);
    let uncopied = f.command(|root| fs::remove_file(root.join("grande.bin")).unwrap());
    assert_eq!(uncopied, 1);
    let id = f.announced();
    assert!(f.copies.view(&id).unwrap().files[0].unsaved);
    assert_eq!(f.undo(&id, OnConflict::Ask).failed, ["grande.bin"]);

    f.write("src/a.txt", "x");
    let id = f.announced();
    f.copies
        .sweep(now() + CopyLimits::default().max_age_secs + 1);
    assert_eq!(f.copies.view(&id).unwrap_err(), CopyError::NotFound);
    assert!(listed(&f.data.path().join("objects")).is_empty() || f.copies.sets().is_empty());
}

#[test]
fn the_space_limit_drops_the_oldest_sets_and_deleting_a_chat_drops_its_copies() {
    let f = fixture(CopyLimits {
        max_bytes: 30,
        ..CopyLimits::default()
    });
    f.write("src/a.txt", "0123456789");
    let old = f.announced();
    f.write("src/b.txt", "abcdefghijklmnopqrstuvwxy");
    let new = f.announced();
    f.copies.sweep(now());
    assert!(f.copies.view(&old).is_err());
    assert!(f.copies.view(&new).is_ok());
    f.copies.forget("chat");
    assert!(f.copies.view(&new).is_err());
}

#[test]
fn a_folder_over_the_limits_never_looks_newly_created() {
    let f = fixture(CopyLimits {
        max_tree_files: 1,
        max_tree_bytes: 6,
        ..CopyLimits::default()
    });
    f.command(|root| fs::write(root.join("0.txt"), "nuevo").unwrap());
    let id = f.announced();
    let files = f.copies.view(&id).unwrap().files;
    assert_eq!(files.len(), 1, "{files:?}");
    f.undo(&id, OnConflict::Ask);
    assert!(!f.root().join("0.txt").exists());
    assert_eq!(f.read("src/a.txt").unwrap(), "uno\ndos\n");
    assert_eq!(f.read("src/b.txt").unwrap(), "be\n");
}

#[test]
fn a_running_command_is_not_closed_by_the_end_of_an_answer() {
    let f = fixture(CopyLimits::default());
    let ticket = f.copies.begin_tree("chat", f.root()).unwrap();
    assert!(f.copies.announce("chat").is_empty());
    fs::remove_file(f.root().join("src/a.txt")).unwrap();
    f.copies.finish(ticket).unwrap();
    assert!(f.copies.announce("chat")[0].contains("src/a.txt"));
}

#[test]
fn deleting_a_chat_leaves_no_content_and_foreign_files_stay() {
    let f = fixture(CopyLimits::default());
    f.write("nueva/x.txt", "x");
    let id = f.announced();
    fs::write(f.root().join("nueva/mio.txt"), "mio").unwrap();
    let done = f.undo(&id, OnConflict::Ask);
    assert!(done.failed.is_empty());
    assert_eq!(done.set.state, SetState::Undone);
    assert_eq!(f.read("nueva/mio.txt").unwrap(), "mio");
    f.copies.forget("chat");
    assert!(listed(&f.data.path().join("objects")).is_empty());
}

#[test]
fn git_is_never_copied_nor_written() {
    let f = fixture(CopyLimits::default());
    for path in [".git/HEAD", ".GIT./HEAD", "../fuera"] {
        let ticket = f.copies.begin_file("chat", f.root(), path).unwrap();
        assert!(ticket.is_none(), "{path}");
        assert!(safe(f.root(), path).is_none(), "{path}");
    }
}

#[test]
fn a_link_that_appears_later_is_not_written_through() {
    let f = fixture(CopyLimits::default());
    f.write("sub/x.txt", "x");
    let id = f.announced();
    let outside = tempfile::tempdir().unwrap();
    fs::write(outside.path().join("x.txt"), "ajeno").unwrap();
    fs::remove_dir_all(f.root().join("sub")).unwrap();
    #[cfg(windows)]
    {
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J", "sub"])
            .arg(outside.path())
            .current_dir(f.root())
            .output()
            .unwrap();
        assert!(made.status.success(), "{made:?}");
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(outside.path(), f.root().join("sub")).unwrap();
    let done = f.undo(&id, OnConflict::Overwrite);
    assert!(!done.failed.is_empty());
    assert_eq!(
        fs::read_to_string(outside.path().join("x.txt")).unwrap(),
        "ajeno"
    );
}

#[test]
fn the_difference_shows_what_changed() {
    let f = fixture(CopyLimits::default());
    f.write("src/a.txt", "uno\n2\n");
    let id = f.announced();
    assert_eq!(
        f.copies.diff(&id, "src/a.txt").unwrap().unwrap(),
        " uno\n-dos\n+2\n"
    );
    assert_eq!(f.copies.diff(&id, "no"), Err(CopyError::NotFound));
}
