use std::{collections::BTreeMap, fmt::Write as _, ops::RangeInclusive};

pub use crate::patch::ChangeKind;
use crate::patch::{FilePatch, Hunk, parse_git_patch};

/// Budget for a single provider call, including instructions and output.
#[derive(Debug, Clone)]
pub struct PreparationConfig {
    pub context_tokens: usize,
    pub reserved_tokens: usize,
    pub exclusions: ExclusionRules,
}

impl Default for PreparationConfig {
    fn default() -> Self {
        Self {
            context_tokens: 16_000,
            reserved_tokens: 4_000,
            exclusions: ExclusionRules::default(),
        }
    }
}

/// Editable path rules. File names, suffixes and directory segments match
/// ASCII case-insensitively on either side of a change; binaries always stay out.
#[derive(Debug, Clone)]
pub struct ExclusionRules {
    pub lockfile_names: Vec<String>,
    pub generated_directories: Vec<String>,
    pub generated_suffixes: Vec<String>,
    pub minified_suffixes: Vec<String>,
    pub vendored_directories: Vec<String>,
}

impl Default for ExclusionRules {
    fn default() -> Self {
        fn strings(values: &[&str]) -> Vec<String> {
            values.iter().map(ToString::to_string).collect()
        }
        Self {
            lockfile_names: strings(&[
                "Cargo.lock",
                "package-lock.json",
                "npm-shrinkwrap.json",
                "pnpm-lock.yaml",
                "yarn.lock",
                "bun.lock",
                "bun.lockb",
                "poetry.lock",
                "uv.lock",
                "Pipfile.lock",
                "Gemfile.lock",
                "composer.lock",
            ]),
            generated_directories: strings(&["generated", "dist"]),
            generated_suffixes: strings(&[".generated.rs", ".generated.ts", ".g.dart", ".pb.go"]),
            minified_suffixes: strings(&[".min.js", ".min.css", ".min.mjs"]),
            vendored_directories: strings(&["vendor", "vendored", "node_modules", "third_party"]),
        }
    }
}

impl ExclusionRules {
    fn exclusion(&self, path: &str) -> Option<OmissionReason> {
        let (directories, name) = path.rsplit_once('/').unwrap_or(("", path));
        let matches_directory = |rules: &[String]| {
            directories
                .split('/')
                .any(|part| rules.iter().any(|rule| rule.eq_ignore_ascii_case(part)))
        };
        let matches_suffix = |rules: &[String]| {
            rules.iter().any(|rule| {
                name.len()
                    .checked_sub(rule.len())
                    .and_then(|start| name.get(start..))
                    .is_some_and(|suffix| suffix.eq_ignore_ascii_case(rule))
            })
        };
        if self
            .lockfile_names
            .iter()
            .any(|rule| rule.eq_ignore_ascii_case(name))
        {
            Some(OmissionReason::Lockfile)
        } else if matches_directory(&self.vendored_directories) {
            Some(OmissionReason::Vendored)
        } else if matches_directory(&self.generated_directories)
            || matches_suffix(&self.generated_suffixes)
        {
            Some(OmissionReason::Generated)
        } else if matches_suffix(&self.minified_suffixes) {
            Some(OmissionReason::Minified)
        } else {
            None
        }
    }
}

/// Why a file or part of a hunk was excluded from the input.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OmissionReason {
    Binary,
    Lockfile,
    Generated,
    Minified,
    Vendored,
    HunkTruncated,
    OverBudget,
}

/// An omission that can be displayed with the result.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Omission {
    pub path: String,
    pub reason: OmissionReason,
    pub reference: Option<String>,
}

/// Why preparation could not produce a safe input plan.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum PreparationError {
    #[error("expected a standard unified Git patch with a/ and b/ paths")]
    InvalidPatch,
    #[error("token budget must leave room for the delimited manifest after reservations")]
    InvalidBudget,
}

/// Location corresponding to a fragment actually present in the model input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceLocation {
    pub kind: ChangeKind,
    pub path: String,
    pub old_path: Option<String>,
    pub new_path: Option<String>,
    pub old_lines: Option<RangeInclusive<u32>>,
    pub new_lines: Option<RangeInclusive<u32>>,
    pub truncated: bool,
}

/// References available to a specific model response.
#[derive(Debug, Default)]
pub struct CitationScope {
    locations: BTreeMap<String, SourceLocation>,
}

impl CitationScope {
    pub fn resolve(&self, id: &str) -> Option<&SourceLocation> {
        self.locations.get(id)
    }

    pub(crate) fn locations(&self) -> &BTreeMap<String, SourceLocation> {
        &self.locations
    }
}

/// One file of a group's manifest, as data. It mirrors the `<manifest>` line
/// the provider receives, so a privacy view can show what is sent without
/// parsing the request text.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ManifestEntry {
    /// File identifier in the request (`F1`).
    pub id: String,
    /// Path shown to the model (the new path for renames and copies).
    pub path: String,
    /// Previous path, only when it differs from `path`.
    pub old_path: Option<String>,
    /// Kind of change.
    pub kind: ChangeKind,
    /// Lines added in the whole file, as listed in the manifest.
    pub added: usize,
    /// Lines deleted in the whole file, as listed in the manifest.
    pub deleted: usize,
    /// IDs (`F1:H2`) of the hunks whose content travels in this group's request.
    pub hunks: Vec<String>,
    /// Whether any hunk of this file was cut short in this group's request.
    pub truncated: bool,
}

/// One delimited request body and the exact references it exposes.
#[derive(Debug)]
pub struct ReviewGroup {
    input: String,
    manifest: Vec<ManifestEntry>,
    scope: CitationScope,
}

impl ReviewGroup {
    /// The files of this request in order, as data. A file split across
    /// groups appears in each of them with only the hunks that group sends.
    pub fn manifest(&self) -> &[ManifestEntry] {
        &self.manifest
    }

    pub fn input(&self) -> &str {
        &self.input
    }

    pub fn scope(&self) -> &CitationScope {
        &self.scope
    }

    /// Conservative estimate of one token per UTF-8 byte, including framing.
    pub fn estimated_tokens(&self) -> usize {
        self.input.len()
    }
}

/// The direct request or ordered map requests for a diff.
#[derive(Debug)]
pub struct PreparedDiff {
    groups: Vec<ReviewGroup>,
    omissions: Vec<Omission>,
}

impl PreparedDiff {
    pub fn groups(&self) -> &[ReviewGroup] {
        &self.groups
    }

    pub fn is_divided(&self) -> bool {
        self.groups.len() > 1
    }

    pub fn omissions(&self) -> &[Omission] {
        &self.omissions
    }

    /// Restrict consolidation to references carried by the partial summaries
    /// sent to the model. IDs that did not occur in a map request are ignored.
    pub fn reduction_scope<'a>(
        &self,
        sent_refs: impl IntoIterator<Item = &'a str>,
    ) -> CitationScope {
        let locations = sent_refs
            .into_iter()
            .filter_map(|id| {
                self.groups
                    .iter()
                    .find_map(|group| group.scope.resolve(id))
                    .map(|location| (id.to_owned(), location.clone()))
            })
            .collect();
        CitationScope { locations }
    }
}

const MANIFEST_OPEN: &str = "<manifest>\n";
const MANIFEST_CLOSE: &str = "</manifest>\n";
const MANIFEST_FRAME: usize = MANIFEST_OPEN.len() + MANIFEST_CLOSE.len();

/// Prepare a UTF-8 unified Git patch without accessing the repository.
pub fn prepare_diff(
    patch: &str,
    config: &PreparationConfig,
) -> Result<PreparedDiff, PreparationError> {
    let budget = config
        .context_tokens
        .checked_sub(config.reserved_tokens)
        .and_then(|available| available.checked_sub(MANIFEST_FRAME))
        .ok_or(PreparationError::InvalidBudget)?;
    let files = parse_git_patch(patch).ok_or(PreparationError::InvalidPatch)?;
    let mut omissions = Vec::new();
    let mut groups = Vec::new();
    let mut group = GroupBuilder::default();
    let mut file_count = 0;
    for file in &files {
        let reason = if file.binary {
            Some(OmissionReason::Binary)
        } else {
            [file.new_path.as_deref(), file.old_path.as_deref()]
                .into_iter()
                .flatten()
                .find_map(|path| config.exclusions.exclusion(path))
        };
        if let Some(reason) = reason {
            omissions.push(Omission {
                path: file.path().to_owned(),
                reason,
                reference: None,
            });
            continue;
        }
        file_count += 1;
        let file_id = format!("F{file_count}");
        let entry = manifest_entry(file, &file_id);
        let record = manifest_record(file, &file_id);
        let fragment_budget = budget.saturating_sub(entry.len());
        let mut fragments = Vec::new();
        // Metadata-only changes still expose an evidence fragment with no line range.
        for (index, hunk) in file
            .hunks
            .iter()
            .map(Some)
            .chain(file.hunks.is_empty().then_some(None))
            .enumerate()
        {
            let id = format!("{file_id}:H{}", index + 1);
            let rendered = match hunk {
                Some(hunk) => render_hunk(file, hunk, &file_id, &id, fragment_budget),
                None => render_metadata(file, &file_id, &id, fragment_budget),
            };
            let reason = match &rendered {
                None => Some(OmissionReason::OverBudget),
                Some((_, location)) if location.truncated => Some(OmissionReason::HunkTruncated),
                Some(_) => None,
            };
            if let Some(reason) = reason {
                omissions.push(Omission {
                    path: file.path().to_owned(),
                    reason,
                    reference: Some(id.clone()),
                });
            }
            if let Some((text, location)) = rendered {
                fragments.push((id, text, location));
            }
        }
        if fragments.is_empty() {
            continue;
        }
        let file_size = entry.len()
            + fragments
                .iter()
                .map(|(_, text, _)| text.len())
                .sum::<usize>();
        if file_size > budget || group.len() + file_size > budget {
            group.flush(&mut groups);
        }
        group.begin_file(&entry, &record);
        for (id, text, location) in fragments {
            if group.len() + text.len() > budget {
                group.flush(&mut groups);
                group.begin_file(&entry, &record);
            }
            group.content.push_str(&text);
            group.add_hunk(&id, location.truncated);
            group.scope.locations.insert(id, location);
        }
    }
    group.flush(&mut groups);
    Ok(PreparedDiff { groups, omissions })
}

#[derive(Default)]
struct GroupBuilder {
    manifest: String,
    entries: Vec<ManifestEntry>,
    content: String,
    scope: CitationScope,
}

impl GroupBuilder {
    fn len(&self) -> usize {
        self.manifest.len() + self.content.len()
    }

    /// Lists a file in the manifest, both as request text and as data.
    fn begin_file(&mut self, text: &str, record: &ManifestEntry) {
        self.manifest.push_str(text);
        self.entries.push(record.clone());
    }

    /// Records that the hunk `id` of the file listed last travels in this group.
    fn add_hunk(&mut self, id: &str, truncated: bool) {
        if let Some(entry) = self.entries.last_mut() {
            entry.hunks.push(id.to_owned());
            entry.truncated |= truncated;
        }
    }

    fn flush(&mut self, groups: &mut Vec<ReviewGroup>) {
        if self.scope.locations.is_empty() {
            return;
        }
        let input = format!(
            "{MANIFEST_OPEN}{}{MANIFEST_CLOSE}{}",
            self.manifest, self.content
        );
        groups.push(ReviewGroup {
            input,
            manifest: std::mem::take(&mut self.entries),
            scope: std::mem::take(&mut self.scope),
        });
        self.manifest.clear();
        self.content.clear();
    }
}

fn line_counts(file: &FilePatch<'_>) -> (usize, usize) {
    let mut added = 0;
    let mut deleted = 0;
    for line in file.hunks.iter().flat_map(|hunk| &hunk.lines) {
        added += usize::from(line.starts_with('+'));
        deleted += usize::from(line.starts_with('-'));
    }
    (added, deleted)
}

fn manifest_record(file: &FilePatch<'_>, id: &str) -> ManifestEntry {
    let (added, deleted) = line_counts(file);
    let old_path = file
        .old_path
        .clone()
        .filter(|old| file.new_path.as_deref().is_some_and(|new| new != old));
    ManifestEntry {
        id: id.to_owned(),
        path: file.path().to_owned(),
        old_path,
        kind: file.kind,
        added,
        deleted,
        hunks: Vec::new(),
        truncated: false,
    }
}

fn manifest_entry(file: &FilePatch<'_>, id: &str) -> String {
    let (added, deleted) = line_counts(file);
    let path = escape(&format!("{:?}", file.path()));
    let mut entry = format!("{id} {} {path} +{added} -{deleted}", file.kind.code());
    if let Some(old) = &file.old_path
        && file.new_path.as_deref().is_some_and(|new| new != old)
    {
        let _ = write!(entry, " from={}", escape(&format!("{old:?}")));
    }
    entry.push('\n');
    entry
}

fn render_hunk(
    file: &FilePatch<'_>,
    hunk: &Hunk<'_>,
    file_id: &str,
    id: &str,
    budget: usize,
) -> Option<(String, SourceLocation)> {
    const CLOSE: &str = "</hunk>\n";
    const TRUNCATED: &str = "<truncated/>\n";
    let section = if hunk.section.is_empty() {
        String::new()
    } else {
        format!("section: {}\n", escape(hunk.section))
    };
    let header = |old: Option<&RangeInclusive<u32>>, new: Option<&RangeInclusive<u32>>| {
        format!(
            "<hunk id=\"{id}\" file=\"{file_id}\" old_lines=\"{}\" new_lines=\"{}\">\n",
            range_label(old),
            range_label(new),
        )
    };
    let (old, new) = hunk.ranges(hunk.lines.len());
    let full_header = header(old.as_ref(), new.as_ref());
    let overhead = full_header.len() + section.len() + CLOSE.len();
    let full_budget = budget.checked_sub(overhead);
    let mut body = String::new();
    let mut included = 0;
    if let Some(full_budget) = full_budget {
        for line in &hunk.lines {
            if escaped_len(line) >= full_budget - body.len() {
                break;
            }
            push_escaped(&mut body, line);
            body.push('\n');
            included += 1;
        }
    }
    if included == hunk.lines.len() && full_budget.is_some() {
        return Some((
            format!("{full_header}{section}{body}{CLOSE}"),
            location(file, old, new, false),
        ));
    }

    // The full ranges give an upper bound for the truncated header's length.
    let truncated_budget = budget.checked_sub(overhead + TRUNCATED.len())?;
    while body.len() > truncated_budget {
        body.pop(); // newline
        body.truncate(body.rfind('\n').map_or(0, |index| index + 1));
        included -= 1;
    }
    if included == 0 {
        // Preserve a UTF-8 prefix when the first changed line alone exceeds the budget.
        let mut remaining = truncated_budget.checked_sub(1)?;
        for character in hunk.lines.first()?.chars() {
            let size = escaped_char_len(character);
            if size > remaining {
                break;
            }
            push_escaped_char(&mut body, character);
            remaining -= size;
        }
        if body.chars().count() <= 1 {
            return None;
        }
        body.push('\n');
        included = 1;
    }
    let (old, new) = hunk.ranges(included);
    let header = header(old.as_ref(), new.as_ref());
    Some((
        format!("{header}{section}{body}{TRUNCATED}{CLOSE}"),
        location(file, old, new, true),
    ))
}

fn render_metadata(
    file: &FilePatch<'_>,
    file_id: &str,
    id: &str,
    budget: usize,
) -> Option<(String, SourceLocation)> {
    let mut text = format!("<hunk id=\"{id}\" file=\"{file_id}\" kind=\"metadata\">\n");
    for line in &file.metadata {
        let _ = writeln!(text, "{}", escape(line));
    }
    text.push_str("</hunk>\n");
    (text.len() <= budget).then(|| (text, location(file, None, None, false)))
}

fn location(
    file: &FilePatch<'_>,
    old_lines: Option<RangeInclusive<u32>>,
    new_lines: Option<RangeInclusive<u32>>,
    truncated: bool,
) -> SourceLocation {
    SourceLocation {
        kind: file.kind,
        path: file.path().to_owned(),
        old_path: file.old_path.clone(),
        new_path: file.new_path.clone(),
        old_lines,
        new_lines,
        truncated,
    }
}

fn range_label(range: Option<&RangeInclusive<u32>>) -> String {
    range.map_or_else(
        || "-".to_owned(),
        |range| format!("{}-{}", range.start(), range.end()),
    )
}

fn escape(data: &str) -> String {
    let mut escaped = String::with_capacity(data.len());
    push_escaped(&mut escaped, data);
    escaped
}

fn escaped_len(data: &str) -> usize {
    data.chars().map(escaped_char_len).sum()
}

fn escaped_char_len(character: char) -> usize {
    entity(character).map_or(character.len_utf8(), str::len)
}

fn push_escaped(output: &mut String, data: &str) {
    for character in data.chars() {
        push_escaped_char(output, character);
    }
}

fn push_escaped_char(output: &mut String, character: char) {
    if let Some(escaped) = entity(character) {
        output.push_str(escaped);
    } else {
        output.push(character);
    }
}

fn entity(character: char) -> Option<&'static str> {
    match character {
        '&' => Some("&amp;"),
        '<' => Some("&lt;"),
        '>' => Some("&gt;"),
        _ => None,
    }
}
