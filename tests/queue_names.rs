//! The documented start commands must run every queue the app uses, and the scheduler.

use std::collections::BTreeSet;
use std::path::Path;

fn read(path: &str) -> String {
    std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(path)).unwrap()
}

fn rust_sources(directory: &Path, sources: &mut Vec<String>) {
    for entry in std::fs::read_dir(directory).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            rust_sources(&path, sources);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            sources.push(std::fs::read_to_string(path).unwrap());
        }
    }
}

/// The queue of every `#[job]`, which is `default` when the attribute names none.
fn job_queues() -> BTreeSet<String> {
    let mut sources = Vec::new();
    rust_sources(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut sources);
    sources
        .iter()
        .flat_map(|source| source.lines())
        .filter(|line| line.trim_start().starts_with("#[job"))
        .map(|line| match line.split_once("queue = \"") {
            Some((_, rest)) => rest.split('"').next().unwrap().to_string(),
            None => "default".to_string(),
        })
        .chain(["default".to_string()])
        .collect()
}

/// The queues of each `queue:work --queue` command in a file.
fn workers(path: &str) -> Vec<BTreeSet<String>> {
    read(path)
        .split("queue:work --queue ")
        .skip(1)
        .map(|rest| {
            rest.split(|character: char| character.is_whitespace() || matches!(character, '"' | '\\' | '`'))
                .next()
                .unwrap()
                .split(',')
                .map(str::to_string)
                .collect()
        })
        .collect()
}

#[test]
fn documented_workers_cover_every_job_queue() {
    let queues = job_queues();
    assert!(queues.contains("proposals"), "no job queues found in src: {queues:?}");

    for path in ["README.md", "package.json"] {
        let covered: BTreeSet<String> = workers(path).into_iter().flatten().collect();
        assert_eq!(
            covered, queues,
            "{path} must start workers for exactly the queues that jobs use"
        );
    }
}

#[test]
fn the_server_has_a_worker_for_every_job_queue() {
    let covered: BTreeSet<String> = ["sign-in", "webhooks", "default", "ai"]
        .into_iter()
        .flat_map(|name| workers(&format!("deploy/systemd/books-worker-{name}@.service")))
        .flatten()
        .collect();
    assert_eq!(covered, job_queues());
}

#[test]
fn production_gives_sign_in_codes_a_worker_of_their_own() {
    for path in ["README.md", "deploy/systemd/books-worker-sign-in@.service"] {
        let workers = workers(path);
        let codes: Vec<_> = workers.iter().filter(|queues| queues.contains("sign-in")).collect();
        assert_eq!(
            codes,
            [&BTreeSet::from(["sign-in".to_string()])],
            "a person waits for the code, so no other job may come first: {workers:?}"
        );
    }
}

#[test]
fn production_keeps_slow_ai_jobs_away_from_leased_proposals() {
    let workers = workers("README.md");
    assert!(
        !workers
            .iter()
            .any(|queues| queues.contains("ai") && queues.contains("proposals")),
        "an AI job can outlast a proposal's lease, so they need separate workers: {workers:?}"
    );
}

#[test]
fn production_gives_webhooks_a_worker_of_their_own() {
    let workers = workers("README.md");
    let webhooks: Vec<_> = workers.iter().filter(|queues| queues.contains("webhooks")).collect();
    assert_eq!(
        webhooks,
        [&BTreeSet::from(["webhooks".to_string()])],
        "a slow receiver may hold up nothing but other webhooks: {workers:?}"
    );
}

#[test]
fn the_scheduler_is_part_of_every_documented_start() {
    assert!(read("README.md").contains("* * * * * cd /path/to/books && ./target/release/books schedule:run"));

    let package: serde_json::Value = serde_json::from_str(&read("package.json")).unwrap();
    let scripts = &package["scripts"];
    assert!(scripts["dev"].as_str().unwrap().contains("npm run dev:schedule"));
    assert!(scripts["dev:schedule"].as_str().unwrap().contains("schedule:work"));
}
