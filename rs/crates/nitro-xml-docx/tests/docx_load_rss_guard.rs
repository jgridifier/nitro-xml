// SPDX-License-Identifier: MIT
//! Guard for the `docx_load` fuzz memory finding (docs/fuzz-report-2026-11.md): loading every
//! `docx_load` fuzz corpus file must stay under libFuzzer's 1 GiB RSS limit.
//!
//! Each file is loaded in a fresh child process (a re-exec of this test binary), because the fuzz
//! limit applies to one process replaying one input and VmHWM only ever grows. The corpus is the
//! curated seeds (`rs/fuzz/seed/docx_load`) plus the checked-in must-open fixtures
//! (`fixtures/fuzz/docx`), so the 150k-paragraph fixture cannot be quietly demoted: the test
//! requires it to be present.
//!
//! A native or plain `-Zsanitizer=address` test build does not reproduce the libFuzzer finding:
//! on main `ae2fe978` this test peaks at 955 MiB under ASAN, while the libFuzzer `docx_load`
//! binary peaks at 1026 MB and is killed by the 1 GiB limit. The authoritative guard is
//! `scripts/ci/docx_load_rss_guard.sh`, which replays the corpus with the libFuzzer binary.
use std::path::{Path, PathBuf};
use std::process::Command;

/// libFuzzer `-rss_limit_mb=1024`.
const LIMIT_KIB: u64 = 1024 * 1024;
const CHILD_ENV: &str = "NITRO_DOCX_RSS_GUARD_FILE";
const MUST_INCLUDE: &str = "repeated-paragraphs-150k.docx";

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(3)
        .expect("repo root")
        .to_path_buf()
}

fn corpus() -> Vec<PathBuf> {
    let root = repo_root();
    let mut files = Vec::new();
    for dir in ["rs/fuzz/seed/docx_load", "fixtures/fuzz/docx"] {
        let mut entries: Vec<PathBuf> = std::fs::read_dir(root.join(dir))
            .unwrap_or_else(|e| panic!("read {dir}: {e}"))
            .map(|e| e.expect("dir entry").path())
            .filter(|p| p.is_file())
            .collect();
        entries.sort();
        files.extend(entries);
    }
    files
}

fn vm_hwm_kib() -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").expect("read /proc/self/status");
    let line = status
        .lines()
        .find(|l| l.starts_with("VmHWM:"))
        .expect("VmHWM line");
    line.split_whitespace()
        .nth(1)
        .expect("VmHWM value")
        .parse()
        .expect("VmHWM number")
}

/// Child half: load one file and print its peak RSS. A no-op when run as a normal test.
#[test]
fn child_probe() {
    let Ok(path) = std::env::var(CHILD_ENV) else {
        return;
    };
    let bytes = std::fs::read(&path).expect("read corpus file");
    // The result itself is not the point (fuzz inputs may be rejected); a panic still fails.
    let outcome = nitro_xml_docx::read_package(&bytes).map(|d| d.model.blocks.len());
    println!("RSS_GUARD_KIB={}", vm_hwm_kib());
    println!("RSS_GUARD_BLOCKS={outcome:?}");
}

#[test]
fn docx_load_corpus_peak_rss_under_fuzz_limit() {
    if std::env::var(CHILD_ENV).is_ok() {
        return;
    }
    let files = corpus();
    assert!(
        files.iter().any(|p| p.ends_with(MUST_INCLUDE)),
        "{MUST_INCLUDE} must stay in the docx_load guard corpus"
    );
    let exe = std::env::current_exe().expect("current_exe");
    let mut worst: (u64, String) = (0, String::new());
    let mut over = Vec::new();
    for file in &files {
        let out = Command::new(&exe)
            .args(["--exact", "child_probe", "--nocapture", "--test-threads=1"])
            .env(CHILD_ENV, file)
            .output()
            .expect("spawn child");
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(
            out.status.success(),
            "docx_load child failed on {}: {}\n{}",
            file.display(),
            out.status,
            String::from_utf8_lossy(&out.stderr)
        );
        // The harness prints "test child_probe ... " on the same line as the first output.
        let kib: u64 = stdout
            .lines()
            .find_map(|l| {
                l.find("RSS_GUARD_KIB=")
                    .map(|i| &l[i + "RSS_GUARD_KIB=".len()..])
            })
            .unwrap_or_else(|| panic!("no RSS line for {}:\n{stdout}", file.display()))
            .trim()
            .parse()
            .expect("RSS number");
        let name = file.file_name().unwrap().to_string_lossy().into_owned();
        eprintln!(
            "docx_load peak RSS {:>8.1} MiB  {name}",
            kib as f64 / 1024.0
        );
        if kib > worst.0 {
            worst = (kib, name.clone());
        }
        if kib >= LIMIT_KIB {
            over.push(format!("{name}: {:.1} MiB", kib as f64 / 1024.0));
        }
    }
    eprintln!(
        "docx_load max peak RSS {:.1} MiB ({}) over {} files, limit 1024 MiB",
        worst.0 as f64 / 1024.0,
        worst.1,
        files.len()
    );
    assert!(
        over.is_empty(),
        "docx_load peak RSS must stay under 1 GiB; over the limit: {over:?}"
    );
}
