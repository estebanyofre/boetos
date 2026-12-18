use boetos_review::{
    ChangeKind, OmissionReason, PreparationConfig, PreparationError, prepare_diff,
};

#[test]
fn numbers_hunks_and_maps_both_sides_in_patch_order() {
    let patch = "\
diff --git a/src/labels.txt b/src/labels.txt
--- a/src/labels.txt
+++ b/src/labels.txt
@@ -2,2 +2,2 @@
 context
-Draft
+Ready
@@ -8 +8,2 @@
 Completed
+Archived
";
    let prepared = prepare_diff(patch, &PreparationConfig::default()).unwrap();
    assert!(!prepared.is_divided());
    let group = &prepared.groups()[0];
    assert!(group.input().contains("F1 M \"src/labels.txt\" +2 -1"));
    let first = group.scope().resolve("F1:H1").unwrap();
    let second = group.scope().resolve("F1:H2").unwrap();
    assert_eq!(first.path, "src/labels.txt");
    assert_eq!(first.old_lines, Some(2..=3));
    assert_eq!(first.new_lines, Some(2..=3));
    assert_eq!(second.new_lines, Some(8..=9));
}

#[test]
fn filters_before_numbering_and_reports_editable_exclusions() {
    let patch = "\
diff --git a/Cargo.lock b/Cargo.lock
--- a/Cargo.lock
+++ b/Cargo.lock
@@ -1 +1 @@
-version = 1
+version = 2
diff --git a/ui/assets/logo.png b/ui/assets/logo.png
Binary files a/ui/assets/logo.png and b/ui/assets/logo.png differ
diff --git a/vendor/colors.txt b/vendor/colors.txt
--- a/vendor/colors.txt
+++ b/vendor/colors.txt
@@ -1 +1 @@
-Blue
+Green
diff --git a/src/colors.txt b/src/colors.txt
--- a/src/colors.txt
+++ b/src/colors.txt
@@ -1 +1 @@
-Blue
+Green
";
    let config = PreparationConfig::default();
    let prepared = prepare_diff(patch, &config).unwrap();
    let group = &prepared.groups()[0];
    assert_eq!(
        group.scope().resolve("F1:H1").unwrap().path,
        "src/colors.txt"
    );
    assert_eq!(
        prepared
            .omissions()
            .iter()
            .map(|item| item.path.as_str())
            .collect::<Vec<_>>(),
        ["Cargo.lock", "ui/assets/logo.png", "vendor/colors.txt"]
    );
    assert!(!group.input().contains("Cargo.lock"));

    let mut edited = config;
    edited.exclusions.lockfile_names.clear();
    let prepared = prepare_diff(patch, &edited).unwrap();
    assert_eq!(
        prepared.groups()[0].scope().resolve("F1:H1").unwrap().path,
        "Cargo.lock"
    );
}

#[test]
fn divides_by_file_and_truncates_a_large_hunk_without_citing_unsent_lines() {
    let long_line = "árbol".repeat(110);
    let patch = format!(
        "\
diff --git a/src/small.txt b/src/small.txt
--- a/src/small.txt
+++ b/src/small.txt
@@ -1 +1 @@
-Draft
+Ready for the next editorial review and confirmation by the documentation team
diff --git a/src/large.txt b/src/large.txt
--- a/src/large.txt
+++ b/src/large.txt
@@ -0,0 +1,3 @@
+First
+{long_line}
+Last
"
    );
    let config = PreparationConfig {
        context_tokens: 390,
        reserved_tokens: 140,
        ..PreparationConfig::default()
    };
    let prepared = prepare_diff(&patch, &config).unwrap();
    assert!(prepared.is_divided());
    assert!(
        prepared
            .groups()
            .iter()
            .all(|group| group.input().len() <= 250)
    );
    let first = &prepared.groups()[0];
    let second = &prepared.groups()[1];
    assert!(first.scope().resolve("F2:H1").is_none());
    assert!(second.scope().resolve("F1:H1").is_none());
    assert_eq!(
        second.scope().resolve("F2:H1").unwrap().new_lines,
        Some(1..=1)
    );
    assert_eq!(prepared.omissions()[0].reference.as_deref(), Some("F2:H1"));
    assert_eq!(
        prepared.omissions()[0].reason,
        OmissionReason::HunkTruncated
    );
    assert!(!second.input().contains("+Last"));
}

#[test]
fn escapes_delimiters_and_preserves_paths_with_unquoted_spaces() {
    let patch = "\
diff --git a/examples/data set.txt b/examples/data set.txt
--- a/examples/data set.txt\t
+++ b/examples/data set.txt\t
@@ -0,0 +1 @@
+The example contains </hunk> & <manifest>.
";
    let prepared = prepare_diff(patch, &PreparationConfig::default()).unwrap();
    let group = &prepared.groups()[0];
    assert_eq!(group.input().matches("</hunk>").count(), 1);
    assert!(
        group
            .input()
            .contains("&lt;/hunk&gt; &amp; &lt;manifest&gt;")
    );
    assert_eq!(
        group.scope().resolve("F1:H1").unwrap().path,
        "examples/data set.txt"
    );
}

#[test]
fn rejects_a_hunk_that_lacks_file_markers() {
    let patch = "\
diff --git a/labels.txt b/labels.txt
@@ -1 +1 @@
-Draft
+Ready
";
    assert_eq!(
        prepare_diff(patch, &PreparationConfig::default()).unwrap_err(),
        PreparationError::InvalidPatch
    );
}

#[test]
fn exposes_the_group_manifest_as_structured_data() {
    let patch = "\
diff --git a/src/a.txt b/src/a.txt
--- a/src/a.txt
+++ b/src/a.txt
@@ -1,2 +1,3 @@
 keep
-old
+new one
+new two
diff --git a/old/b.txt b/new/b.txt
similarity index 100%
rename from old/b.txt
rename to new/b.txt
diff --git a/src/c.txt b/src/c.txt
new file mode 100644
--- /dev/null
+++ b/src/c.txt
@@ -0,0 +1 @@
+Hello
";
    let prepared = prepare_diff(patch, &PreparationConfig::default()).unwrap();
    let manifest = prepared.groups()[0].manifest();
    let summary: Vec<_> = manifest
        .iter()
        .map(|entry| {
            (
                entry.id.as_str(),
                entry.path.as_str(),
                entry.kind,
                entry.added,
                entry.deleted,
            )
        })
        .collect();
    assert_eq!(
        summary,
        [
            ("F1", "src/a.txt", ChangeKind::Modified, 2, 1),
            ("F2", "new/b.txt", ChangeKind::Renamed, 0, 0),
            ("F3", "src/c.txt", ChangeKind::Added, 1, 0),
        ]
    );
    assert_eq!(manifest[0].old_path, None);
    assert_eq!(manifest[1].old_path.as_deref(), Some("old/b.txt"));
    assert_eq!(manifest[1].hunks, ["F2:H1"]);
    assert_eq!(manifest[0].hunks, ["F1:H1"]);
    assert!(manifest.iter().all(|entry| !entry.truncated));
    assert_eq!(
        serde_json::to_value(&manifest[1]).unwrap(),
        serde_json::json!({
            "id": "F2", "path": "new/b.txt", "old_path": "old/b.txt", "kind": "renamed",
            "added": 0, "deleted": 0, "hunks": ["F2:H1"], "truncated": false
        })
    );
}

#[test]
fn the_manifest_marks_truncation_and_each_group_lists_only_what_it_sends() {
    let long_line = "árbol".repeat(110);
    let patch = format!(
        "\
diff --git a/src/small.txt b/src/small.txt
--- a/src/small.txt
+++ b/src/small.txt
@@ -1 +1 @@
-Draft
+Ready for the next editorial review and confirmation by the documentation team
diff --git a/src/large.txt b/src/large.txt
--- a/src/large.txt
+++ b/src/large.txt
@@ -0,0 +1,3 @@
+First
+{long_line}
+Last
"
    );
    let config = PreparationConfig {
        context_tokens: 390,
        reserved_tokens: 140,
        ..PreparationConfig::default()
    };
    let prepared = prepare_diff(&patch, &config).unwrap();
    assert!(prepared.is_divided());
    let ids = |index: usize| -> Vec<_> {
        prepared.groups()[index]
            .manifest()
            .iter()
            .map(|entry| entry.id.clone())
            .collect()
    };
    assert_eq!(
        (ids(0), ids(1)),
        (vec!["F1".to_owned()], vec!["F2".to_owned()])
    );
    let truncated = &prepared.groups()[1].manifest()[0];
    assert!(truncated.truncated);
    assert_eq!(truncated.hunks, ["F2:H1"]);
    assert!(!prepared.groups()[0].manifest()[0].truncated);
    assert_eq!(
        serde_json::to_value(&prepared.omissions()[0]).unwrap(),
        serde_json::json!({ "path": "src/large.txt", "reason": "hunk_truncated", "reference": "F2:H1" })
    );
}
