use std::ops::RangeInclusive;

/// How a file changes in the patch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangeKind {
    Added,
    Modified,
    Deleted,
    Renamed,
    Copied,
}

impl ChangeKind {
    pub(crate) fn code(self) -> char {
        match self {
            Self::Added => 'A',
            Self::Modified => 'M',
            Self::Deleted => 'D',
            Self::Renamed => 'R',
            Self::Copied => 'C',
        }
    }
}

pub(crate) struct FilePatch<'a> {
    pub old_path: Option<String>,
    pub new_path: Option<String>,
    pub kind: ChangeKind,
    pub binary: bool,
    pub metadata: Vec<&'a str>,
    pub hunks: Vec<Hunk<'a>>,
}

impl FilePatch<'_> {
    pub fn path(&self) -> &str {
        self.new_path
            .as_deref()
            .or(self.old_path.as_deref())
            .unwrap_or_default()
    }
}

pub(crate) struct Hunk<'a> {
    pub old_start: u32,
    pub new_start: u32,
    pub section: &'a str,
    pub lines: Vec<&'a str>,
}

impl Hunk<'_> {
    pub fn ranges(
        &self,
        lines: usize,
    ) -> (Option<RangeInclusive<u32>>, Option<RangeInclusive<u32>>) {
        let mut old_count = 0;
        let mut new_count = 0;
        for line in self.lines.iter().take(lines) {
            match line.as_bytes().first() {
                Some(b' ') => {
                    old_count += 1;
                    new_count += 1;
                }
                Some(b'-') => old_count += 1,
                Some(b'+') => new_count += 1,
                _ => {}
            }
        }
        (
            line_range(self.old_start, old_count),
            line_range(self.new_start, new_count),
        )
    }
}

fn line_range(start: u32, count: u32) -> Option<RangeInclusive<u32>> {
    count.checked_sub(1).map(|offset| start..=start + offset)
}

fn parse_range(field: &str, prefix: char) -> Option<(u32, u32)> {
    let range = field.strip_prefix(prefix)?;
    let (start, count) = range.split_once(',').unwrap_or((range, "1"));
    let start: u32 = start.parse().ok()?;
    let count: u32 = count.parse().ok()?;
    if count > 0 {
        if start == 0 {
            return None;
        }
        start.checked_add(count - 1)?;
    }
    Some((start, count))
}

fn parse_hunk<'a>(
    header: &'a str,
    lines: &mut std::iter::Peekable<impl Iterator<Item = &'a str>>,
) -> Option<Hunk<'a>> {
    let (coordinates, section) = header.strip_prefix("@@ ")?.split_once(" @@")?;
    let section = if section.is_empty() {
        section
    } else {
        section.strip_prefix(' ')?
    };
    let (old, new) = coordinates.split_once(' ')?;
    let (old_start, mut old_count) = parse_range(old, '-')?;
    let (new_start, mut new_count) = parse_range(new, '+')?;
    if old_count == 0 && new_count == 0 {
        return None;
    }
    let mut hunk = Hunk {
        old_start,
        new_start,
        section,
        lines: Vec::new(),
    };
    while old_count > 0 || new_count > 0 {
        let line = lines.next()?;
        match line.as_bytes().first() {
            Some(b' ') => {
                old_count = old_count.checked_sub(1)?;
                new_count = new_count.checked_sub(1)?;
            }
            Some(b'-') => old_count = old_count.checked_sub(1)?,
            Some(b'+') => new_count = new_count.checked_sub(1)?,
            _ => return None,
        }
        hunk.lines.push(line);
        if let Some(marker) = lines.next_if_eq(&"\\ No newline at end of file") {
            hunk.lines.push(marker);
        }
    }
    Some(hunk)
}

// Git quotes paths using C escapes, including octal bytes for UTF-8.
fn decode_path(path: &str) -> Option<String> {
    let Some(path) = path.strip_prefix('"') else {
        return (!path.is_empty()).then(|| path.to_owned());
    };
    let mut bytes = path.strip_suffix('"')?.bytes();
    let mut decoded = Vec::new();
    while let Some(byte) = bytes.next() {
        match byte {
            b'"' => return None,
            b'\\' => match bytes.next()? {
                b'\\' => decoded.push(b'\\'),
                b'"' => decoded.push(b'"'),
                b'a' => decoded.push(7),
                b'b' => decoded.push(8),
                b't' => decoded.push(b'\t'),
                b'n' => decoded.push(b'\n'),
                b'v' => decoded.push(11),
                b'f' => decoded.push(12),
                b'r' => decoded.push(b'\r'),
                first @ b'0'..=b'3' => {
                    let second = bytes.next()?;
                    let third = bytes.next()?;
                    if !(b'0'..=b'7').contains(&second) || !(b'0'..=b'7').contains(&third) {
                        return None;
                    }
                    decoded.push((first - b'0') * 64 + (second - b'0') * 8 + third - b'0');
                }
                _ => return None,
            },
            byte => decoded.push(byte),
        }
    }
    String::from_utf8(decoded)
        .ok()
        .filter(|path| !path.is_empty())
}

fn side_path(path: &str, prefix: &str) -> Option<Option<String>> {
    if path == "/dev/null" {
        return Some(None);
    }
    let path = decode_path(path)?;
    let path = path.strip_prefix(prefix)?;
    (!path.is_empty()).then(|| Some(path.to_owned()))
}

fn header_paths(header: &str) -> Option<(String, String)> {
    // Git leaves spaces unquoted. For same-path changes prefer the split where
    // both paths match; rename/copy headers supply their paths separately.
    let mut candidate = None;
    for (index, _) in header.match_indices(' ') {
        let (old, new) = header.split_at(index);
        let Some(Some(old)) = side_path(old, "a/") else {
            continue;
        };
        let Some(Some(new)) = side_path(&new[1..], "b/") else {
            continue;
        };
        if old == new {
            return Some((old, new));
        }
        candidate = Some((old, new));
    }
    candidate
}

pub(crate) fn parse_git_patch(patch: &str) -> Option<Vec<FilePatch<'_>>> {
    let mut lines = patch.lines().peekable();
    let mut files = Vec::new();
    while let Some(header) = lines.next() {
        if header.is_empty() {
            continue;
        }
        let (old, new) = header_paths(header.strip_prefix("diff --git ")?)?;
        let mut file = FilePatch {
            old_path: Some(old),
            new_path: Some(new),
            kind: ChangeKind::Modified,
            binary: false,
            metadata: Vec::new(),
            hunks: Vec::new(),
        };
        let mut has_file_markers = false;
        while let Some(line) = lines.next_if(|line| !line.starts_with("diff --git ")) {
            if file.binary {
                continue;
            }
            if line.starts_with("Binary files ") || line == "GIT binary patch" {
                file.binary = true;
            } else if let Some(path) = line.strip_prefix("--- ") {
                if has_file_markers {
                    return None;
                }
                has_file_markers = true;
                file.old_path = side_path(path.trim_end_matches('\t'), "a/")?;
                let path = lines.next()?.strip_prefix("+++ ")?;
                file.new_path = side_path(path.trim_end_matches('\t'), "b/")?;
                file.kind = match (&file.old_path, &file.new_path) {
                    (None, Some(_)) => ChangeKind::Added,
                    (Some(_), None) => ChangeKind::Deleted,
                    (Some(_), Some(_)) => file.kind,
                    (None, None) => return None,
                };
            } else if line.starts_with("@@ ") {
                if !has_file_markers {
                    return None;
                }
                file.hunks.push(parse_hunk(line, &mut lines)?);
            } else if let Some(path) = line.strip_prefix("rename from ") {
                file.kind = ChangeKind::Renamed;
                file.old_path = Some(decode_path(path)?);
            } else if let Some(path) = line.strip_prefix("rename to ") {
                file.new_path = Some(decode_path(path)?);
            } else if let Some(path) = line.strip_prefix("copy from ") {
                file.kind = ChangeKind::Copied;
                file.old_path = Some(decode_path(path)?);
            } else if let Some(path) = line.strip_prefix("copy to ") {
                file.new_path = Some(decode_path(path)?);
            } else if line.starts_with("new file mode ") {
                file.kind = ChangeKind::Added;
                file.old_path = None;
                file.metadata.push(line);
            } else if line.starts_with("deleted file mode ") {
                file.kind = ChangeKind::Deleted;
                file.new_path = None;
                file.metadata.push(line);
            } else if line.starts_with("old mode ") || line.starts_with("new mode ") {
                file.metadata.push(line);
            } else if !line.is_empty()
                && !line.starts_with("index ")
                && !line.starts_with("similarity index ")
                && !line.starts_with("dissimilarity index ")
            {
                return None;
            }
        }
        if file.hunks.is_empty()
            && file.metadata.is_empty()
            && file.kind == ChangeKind::Modified
            && !file.binary
        {
            return None;
        }
        file.binary |= file
            .hunks
            .iter()
            .flat_map(|hunk| &hunk.lines)
            .any(|line| line.contains('\0'));
        files.push(file);
    }
    Some(files)
}
