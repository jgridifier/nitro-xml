// SPDX-License-Identifier: MIT
//! The places in a crate's source that push an undo step, for the per-format tests that require a history-list name
//! for every label those places store. Read from the source so that a new push site cannot be left off a list.

use std::path::Path;

/// One call that stores a step label.
#[derive(Debug)]
pub struct PushSite {
    /// `path:line` of the call.
    pub at: String,
    /// The call matched, such as `.run(` or `run_after_entry(`.
    pub call: &'static str,
    /// The first argument as written: a `"literal"` with its quotes, or the expression.
    pub label: String,
}

/// `.run(` and `.batch(` count only on a receiver named `session`; the rest are matched by name.
const CALLS: &[&str] = &[
    ".run(",
    ".batch(",
    "history.push(",
    "run_after_entry(",
    "apply_op(",
    "apply_op_wrapping(",
    "dispatch_batch(",
];

/// Every push site under `src`, leaving out each file's `mod tests`.
pub fn push_sites(src: &Path) -> std::io::Result<Vec<PushSite>> {
    let mut found = Vec::new();
    let mut dirs = vec![src.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(dir)? {
            let path = entry?.path();
            if path.is_dir() {
                dirs.push(path);
            } else if path.extension().is_some_and(|e| e == "rs") {
                let text = std::fs::read_to_string(&path)?;
                let code = text.split("#[cfg(test)]\nmod tests {").next().unwrap_or("");
                scan(&path.display().to_string(), code, &mut found);
            }
        }
    }
    Ok(found)
}

fn scan(file: &str, code: &str, found: &mut Vec<PushSite>) {
    for &call in CALLS {
        for (i, _) in code.match_indices(call) {
            let before = &code[..i];
            let line_start = before.rfind('\n').map_or(0, |n| n + 1);
            if before[line_start..].trim_start().starts_with("//") || before.ends_with("fn ") {
                continue;
            }
            if call.starts_with('.') && !before.trim_end().ends_with("session") {
                continue;
            }
            let rest = code[i + call.len()..].trim_start();
            let end = match rest.strip_prefix('"') {
                Some(body) => body.find('"').map_or(rest.len(), |n| n + 2),
                None => rest.find([',', '\n']).unwrap_or(rest.len()),
            };
            found.push(PushSite {
                at: format!("{file}:{}", before.matches('\n').count() + 1),
                call,
                label: rest[..end].to_owned(),
            });
        }
    }
}
