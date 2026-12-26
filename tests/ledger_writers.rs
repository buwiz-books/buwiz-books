//! While a business moves from QuickBooks, its books take no other writes. Each writer has to ask for that itself.

use std::path::Path;

const GUARD: &str = "assert_operational_write_allowed(";
const LEDGER_TABLES: [&str; 8] = [
    "journal_headers",
    "journal_lines",
    "accounts",
    "financial_accounts",
    "category_mappings",
    "reconciliations",
    "statement_lines",
    "reconciliation_matches",
];

/// The ledger tables that the SQL of a source file changes. Its unit tests stand at the end and don't count.
fn written_tables(source: &str) -> Vec<&'static str> {
    let code = source.split("#[cfg(test)]").next().unwrap_or_default();
    let words: Vec<&str> = code
        .split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '.'))
        .filter(|word| !word.is_empty())
        .collect();
    LEDGER_TABLES
        .into_iter()
        .filter(|table| {
            words.windows(3).any(|w| {
                let name = |word: &str| word.trim_start_matches("public.") == *table;
                matches!([w[0], w[1]], ["INSERT", "INTO"] | ["DELETE", "FROM"]) && name(w[2])
                    || w[0] == "UPDATE" && name(w[1])
            })
        })
        .collect()
}

fn check(directory: &Path, writers: &mut usize, unguarded: &mut Vec<String>) {
    for entry in std::fs::read_dir(directory).unwrap() {
        let path = entry.unwrap().path();
        if path.ends_with("src/migration") {
            continue;
        }
        if path.is_dir() {
            check(&path, writers, unguarded);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            let source = std::fs::read_to_string(&path).unwrap();
            let tables = written_tables(&source);
            *writers += usize::from(!tables.is_empty());
            if !tables.is_empty() && !source.contains(GUARD) {
                unguarded.push(format!("{} writes {}", path.display(), tables.join(", ")));
            }
        }
    }
}

#[test]
fn every_file_that_writes_the_ledger_asks_whether_it_may() {
    let (mut writers, mut unguarded) = (0, Vec::new());
    check(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut writers,
        &mut unguarded,
    );
    assert!(writers >= 6, "found only {writers} files that write the ledger");
    assert!(unguarded.is_empty(), "call {GUARD}..) in:\n{}", unguarded.join("\n"));
}

#[test]
fn a_write_is_found_across_lines_and_a_read_is_not_one() {
    let source = "db::query!(\"UPDATE\n    public.journal_lines SET\"); \"DELETE FROM accounts\"; \"SELECT 1 FROM reconciliations FOR UPDATE\"";
    assert_eq!(written_tables(source), ["journal_lines", "accounts"]);
}
