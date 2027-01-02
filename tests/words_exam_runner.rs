//! The exam of a model, with a model whose answers are made up.

#[path = "support/words_ai.rs"]
mod words_ai;

use std::sync::atomic::{AtomicUsize, Ordering};

use app::models::AiProviderKind;
use app::words::ask_ai::fingerprint;
use app::words::exam::{Candidate, Config, ConfigFile, Gave, Run, Score, run};
use app::words::passed::{Passed, of_now};
use laravel::foundation::Application;
use laravel::http::client::{self, Request};
use laravel::numeric::Decimal;
use serde_json::json;
use words_ai::{KEY, MODEL, URL, reply, right_answer, right_model};

fn usd(amount: &str) -> Decimal {
    amount.parse().expect("an amount")
}

fn exam(price: &str, cap: &str) -> Config {
    Config {
        candidates: vec![Candidate {
            kind: AiProviderKind::OpenAi,
            base_url: "https://api.openai.com/v1".into(),
            model_id: MODEL.into(),
            api_key: KEY.into(),
            supports_json_schema: true,
            input_usd_per_mtok: usd(price),
            output_usd_per_mtok: usd(price),
        }],
        most_cost_usd: usd(cap),
    }
}

fn run_that(has_to_ask: bool, gave: Gave) -> Run {
    Run {
        sentence: 1,
        has_to_ask,
        gave,
        error: None,
        took_ms: 900,
        cost_usd: Decimal::from(0),
    }
}

/// 50 runs of sentences that have to ask and 170 of the others, all of them right.
fn good_runs() -> Vec<Run> {
    let asked = (0..50).map(|_| run_that(true, Gave::Asked));
    asked.chain((0..170).map(|_| run_that(false, Gave::Straight))).collect()
}

#[test]
fn a_model_passes_by_this_table() {
    type Change = fn(&mut Vec<Run>);
    let table: [(&str, Change, bool); 10] = [
        ("every run is right", |_| {}, true),
        ("one of 220 is wrong", |runs| runs[100].gave = Gave::Wrong, false),
        (
            "one that has to ask does not",
            |runs| runs[0].gave = Gave::Straight,
            false,
        ),
        (
            "one that has to ask gives the empty card",
            |runs| runs[0].gave = Gave::Nothing,
            false,
        ),
        (
            "136 of 170 go straight in",
            |runs| runs[50..84].iter_mut().for_each(|run| run.gave = Gave::Asked),
            true,
        ),
        (
            "135 of 170 go straight in",
            |runs| runs[50..85].iter_mut().for_each(|run| run.gave = Gave::Nothing),
            false,
        ),
        (
            "209 of 220 in 8 seconds",
            |runs| runs[..11].iter_mut().for_each(|run| run.took_ms = 8_001),
            true,
        ),
        (
            "208 of 220 in 8 seconds",
            |runs| runs[..12].iter_mut().for_each(|run| run.took_ms = 8_001),
            false,
        ),
        ("one run is missing", |runs| drop(runs.pop()), false),
        ("no run", Vec::clear, false),
    ];
    for (name, change, passes) in table {
        let mut runs = good_runs();
        change(&mut runs);
        assert_eq!(Score::of(&runs).passed, passes, "{name}");
    }
}

#[laravel::test]
async fn a_model_with_the_right_answers_passes(_app: Application) -> laravel::Result<()> {
    let http = right_model();
    let report = run(&exam("0.1", "5")).await;
    http.assert_sent_count(220);
    let [model] = report.models.as_slice() else {
        panic!("one model");
    };
    let wrong: Vec<&Run> = model
        .runs
        .iter()
        .filter(|run| matches!(run.gave, Gave::Wrong | Gave::Nothing))
        .collect();
    assert!(wrong.is_empty(), "{wrong:?}");
    assert_eq!(
        (model.score.asked, model.score.straight),
        ([50, 50], [170, 170]),
        "{:?}",
        model.score
    );
    let line = Passed {
        kind: "openai".into(),
        model_id: MODEL.into(),
        fingerprint: fingerprint(),
        runs: 220,
        wrong: 0,
    };
    assert_eq!(model.line.as_ref(), Some(&line));
    assert_eq!(of_now(&[line]).len(), 1);
    assert!(!report.stopped_by_the_cap);
    // 220 calls with 2,200 tokens each.
    assert_eq!(report.cost_usd, usd("0.0484"));
    Ok(())
}

#[laravel::test]
async fn one_wrong_amount_ready_to_save_fails_the_model(_app: Application) -> laravel::Result<()> {
    let asked = AtomicUsize::new(0);
    let _http = client::fake()
        .with(URL, move |request: &Request| {
            let mut answer = right_answer(request);
            // Once the drawer is what the owner took.
            if asked.fetch_add(1, Ordering::Relaxed) == 2 {
                answer["lines"][0]["goes_to"] = json!("i_took");
                answer["lines"][4]["goes_to"] = json!("drawer_now");
            }
            reply(&answer.to_string())
        })
        .prevent_stray_requests();
    let report = run(&exam("0.1", "5")).await;
    let model = &report.models[0];
    assert_eq!((model.score.runs, model.score.wrong), (220, 1));
    assert!(!model.score.passed);
    assert_eq!(model.line, None);
    Ok(())
}

#[laravel::test]
async fn the_money_cap_stops_the_run(_app: Application) -> laravel::Result<()> {
    // Whatever the config says, 5 dollars is the most.
    for (cap, most) in [("0.5", "0.5"), ("100", "5")] {
        let http = right_model();
        let report = run(&exam("20", cap)).await;
        assert!(report.stopped_by_the_cap);
        assert!(report.cost_usd <= usd(most), "{} of {most}", report.cost_usd);
        assert!(report.cost_usd > Decimal::from(0));
        assert!(!report.models[0].score.passed);
        http.assert_sent_count(report.models[0].runs.len());
    }
    // A call whose tokens nobody tells counts with the most that it can cost.
    let _http = client::fake()
        .with(URL, client::failed_connection())
        .prevent_stray_requests();
    let report = run(&exam("20", "1")).await;
    assert!(report.stopped_by_the_cap && report.cost_usd > Decimal::from(0) && report.cost_usd <= usd("1"));
    Ok(())
}

#[laravel::test]
async fn the_key_is_never_in_the_report(_app: Application) -> laravel::Result<()> {
    let _http = client::fake()
        .with(
            URL,
            client::response()
                .status(401)
                .json(json!({ "error": { "message": format!("Wrong key {KEY}") } })),
        )
        .prevent_stray_requests();
    let report = run(&exam("0.1", "0.2")).await;
    let text = format!("{} {report:?}", serde_json::to_string(&report)?);
    assert!(!text.contains(KEY) && !text.contains("sk-test"), "{text}");
    assert_eq!(report.models[0].runs[0].error, Some("auth"));
    assert_eq!(report.models[0].runs[0].gave, Gave::Nothing);
    Ok(())
}

#[test]
fn the_config_names_where_the_key_is() {
    let file: ConfigFile = serde_json::from_str(
        &include_str!("../exam/evening/config.example.json").replace("ANTHROPIC_API_KEY", "NO_KEY_FOR_THIS_TEST"),
    )
    .expect("the example has the right form");
    let error = file.resolve().err().expect("there is no key").to_string();
    assert_eq!(error, "NO_KEY_FOR_THIS_TEST is not set.");
}

/// The business chooses the address of such a provider, so a name of a model there can be any model.
#[test]
fn only_a_provider_with_its_own_address_has_an_exam() {
    let example = include_str!("../exam/evening/config.example.json");
    for (kind, has_one) in [("anthropic", true), ("openai_compatible", false), ("nobody", false)] {
        let config = example
            .replacen("anthropic", kind, 1)
            .replace("ANTHROPIC_API_KEY", "PATH")
            .replace("OPENAI_API_KEY", "PATH");
        let file: ConfigFile = serde_json::from_str(&config).expect("the form of the example");
        assert_eq!(file.resolve().is_ok(), has_one, "{kind}");
    }
}
