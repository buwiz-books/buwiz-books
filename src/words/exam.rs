//! The exam of a model: the 44 sentences of exam/evening/sentences.json, each five times, in the same way as the page
//! reads a sentence. It has no workspace and writes nothing in the database.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use laravel::numeric::Decimal;
use serde::{Deserialize, Serialize};

use super::ask_ai::{self, LONGEST_WAIT, MOST_TRIES};
use super::card::{Card, Goes, Who, money_as_typed};
use super::names::{BOX_AT_HOME, Found, Names, Place, PlaceSort};
use super::numbers::{Cut, cut};
use super::passed::{Passed, RUNS};
use super::slip::{Answer, check};
use crate::actions::cost_words;
use crate::actions::day_sum::DRAWER;
use crate::ai::providers::{self, ProviderTarget};
use crate::ai::usage::TokenEstimate;
use crate::ai::{AiError, AiRequest, RequestBudget, parse_json_strict, second_request, usable};
use crate::models::AiProviderKind;

/// The most that one run of the command may cost, in USD, whatever the config says.
const MOST_COST: i64 = 5;
const REPEATS: usize = 5;
const FAST: Duration = Duration::from_secs(8);

#[derive(Deserialize)]
struct Exam {
    people: BTreeMap<String, Vec<String>>,
    sentences: Vec<Sentence>,
}

#[derive(Deserialize)]
struct Sentence {
    no: u32,
    shop: String,
    sentence: String,
    blanks: Vec<Expected>,
    asks: Vec<serde_json::Value>,
    not_money: Vec<String>,
    taken_back: Vec<String>,
}

/// A blank as the file writes it. Without a place it is the drawer.
#[derive(Debug, Deserialize)]
struct Expected {
    goes_to: String,
    amount: Decimal,
    what: Option<String>,
    person: Option<String>,
    new_person: Option<String>,
    place: Option<String>,
}

static EXAM: LazyLock<Exam> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../exam/evening/sentences.json")).expect("sentences.json has the exam")
});

/// What one run of a sentence gave.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Gave {
    /// An amount, a place, a person or a direction that the sentence does not say, and that no question stops.
    Wrong,
    /// At least one number waits for the person, and everything else is right.
    Asked,
    /// Everything is right and ready to save.
    Straight,
    /// The empty card.
    Nothing,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Run {
    pub sentence: u32,
    /// Whether this sentence has a number that nobody can place without the person.
    pub has_to_ask: bool,
    pub gave: Gave,
    /// The class of the error that gave the empty card.
    pub error: Option<&'static str>,
    pub took_ms: u64,
    pub cost_usd: Decimal,
}

/// How the runs of a model did, and whether that is enough.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Score {
    pub runs: usize,
    pub wrong: usize,
    /// How often the sentences that have to ask did it, and how often they were read.
    pub asked: [usize; 2],
    /// How often the other sentences went straight in, and how often they were read.
    pub straight: [usize; 2],
    pub fast: usize,
    pub passed: bool,
}

impl Score {
    /// Decided: one wrong run fails the model, and nothing else makes up for it, because a wrong amount that is ready to
    /// save is the one thing that the words may never do. The price is that a good model can fail once by bad luck.
    pub fn of(runs: &[Run]) -> Self {
        let count = |is_one: &dyn Fn(&Run) -> bool| runs.iter().filter(|run| is_one(run)).count();
        let has_to_ask = count(&|run| run.has_to_ask);
        let wrong = count(&|run| run.gave == Gave::Wrong);
        let asked = count(&|run| run.has_to_ask && run.gave == Gave::Asked);
        let straight = count(&|run| !run.has_to_ask && run.gave == Gave::Straight);
        let fast = count(&|run| u128::from(run.took_ms) <= FAST.as_millis());
        let others = runs.len() - has_to_ask;
        Self {
            runs: runs.len(),
            wrong,
            asked: [asked, has_to_ask],
            straight: [straight, others],
            fast,
            passed: runs.len() == RUNS
                && wrong == 0
                && asked == has_to_ask
                && straight * 100 >= others * 80
                && fast * 100 >= runs.len() * 95,
        }
    }
}

/// A model of the exam. Its key is in no report and in no log.
pub struct Candidate {
    pub kind: AiProviderKind,
    pub base_url: String,
    pub model_id: String,
    pub api_key: String,
    pub supports_json_schema: bool,
    pub input_usd_per_mtok: Decimal,
    pub output_usd_per_mtok: Decimal,
}

impl Candidate {
    fn cost(&self, tokens: TokenEstimate) -> Decimal {
        let mtok = Decimal::from(1_000_000);
        (Decimal::from(tokens.tokens_in) * &self.input_usd_per_mtok
            + Decimal::from(tokens.tokens_out) * &self.output_usd_per_mtok)
            / mtok
    }

    fn longest_answer(&self, request: &AiRequest) -> u32 {
        providers::output_limit(self.kind, &self.model_id, request.max_tokens)
    }

    /// The most that one reading can cost: the first call, and a second one after an answer that was cut off.
    fn most_cost(&self, request: &AiRequest) -> Decimal {
        let longest = self.longest_answer(request);
        let second = request.clone().max_tokens(longest.saturating_mul(2));
        self.cost(request.estimate(longest)) + self.cost(second.estimate(self.longest_answer(&second)))
    }

    /// Reads one sentence as the gateway does: one call, and one more after a failure or a wrong shape. With it comes what
    /// it cost. A call whose tokens are not known counts with the most that it can cost.
    async fn read(&self, request: &AiRequest) -> (Result<Answer, AiError>, Decimal) {
        let budget = RequestBudget::new(MOST_TRIES, LONGEST_WAIT);
        let target = ProviderTarget {
            kind: self.kind,
            base_url: &self.base_url,
            api_key: &self.api_key,
            model_id: &self.model_id,
            supports_json_schema: self.supports_json_schema,
            max_http_attempts: MOST_TRIES,
            budget: Some(&budget),
            attempts: Default::default(),
        };
        let mut cost = Decimal::from(0);
        let mut next = request.clone();
        let mut error = AiError::Timeout;
        while budget.can_attempt() {
            let estimate = next.estimate(self.longest_answer(&next));
            match providers::complete(&target, &next).await {
                Ok(reply) => {
                    cost += self.cost(TokenEstimate {
                        tokens_in: reply.tokens_in.map_or(estimate.tokens_in, i64::from),
                        tokens_out: reply.tokens_out.map_or(estimate.tokens_out, i64::from),
                    });
                    if let Some(answer) = usable(request, &reply, parse_json_strict(&reply.text)) {
                        return (Ok(answer), cost);
                    }
                    error = AiError::SchemaInvalid;
                    match second_request(self.longest_answer(request), request, &reply) {
                        Some(second) => next = second,
                        None => return (Err(AiError::Refused), cost),
                    }
                }
                Err(failed) => {
                    cost += self.cost(estimate);
                    error = failed;
                }
            }
        }
        (Err(error), cost)
    }
}

pub struct Config {
    pub candidates: Vec<Candidate>,
    pub most_cost_usd: Decimal,
}

/// The file that the command reads. It names where the key of a model is, and never has one.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConfigFile {
    pub output_dir: PathBuf,
    max_cost_usd: Decimal,
    models: Vec<CandidateFile>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CandidateFile {
    kind: String,
    model_id: String,
    api_key_env: String,
    supports_json_schema: bool,
    input_cost_per_mtok_usd: Decimal,
    output_cost_per_mtok_usd: Decimal,
}

impl ConfigFile {
    /// Reads each key from the environment.
    ///
    /// Decided: only a provider with an address of its own has an exam, because behind an address that a business chooses
    /// the same name can be another model. The price is that such a model never reads a sentence.
    pub fn resolve(self) -> laravel::Result<Config> {
        let mut candidates = Vec::new();
        for model in self.models {
            let kind = AiProviderKind::parse(&model.kind)
                .ok_or_else(|| laravel::Error::msg(format!("The exam does not know the provider {}.", model.kind)))?;
            let base_url = kind.default_base_url().ok_or_else(|| {
                laravel::Error::msg(format!("{} has no address of its own, so it has no exam.", model.kind))
            })?;
            let key = std::env::var(&model.api_key_env)
                .ok()
                .filter(|key| !key.trim().is_empty());
            candidates.push(Candidate {
                kind,
                base_url: base_url.to_owned(),
                api_key: key.ok_or_else(|| laravel::Error::msg(format!("{} is not set.", model.api_key_env)))?,
                model_id: model.model_id,
                supports_json_schema: model.supports_json_schema,
                input_usd_per_mtok: model.input_cost_per_mtok_usd,
                output_usd_per_mtok: model.output_cost_per_mtok_usd,
            });
        }
        Ok(Config {
            candidates,
            most_cost_usd: self.max_cost_usd,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Examined {
    pub kind: &'static str,
    pub model_id: String,
    pub score: Score,
    /// The line for exam/evening/passed.json, when the model passed.
    pub line: Option<Passed>,
    pub runs: Vec<Run>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Report {
    pub fingerprint: String,
    pub cost_usd: Decimal,
    /// The run ended before the next call could pass the cap.
    pub stopped_by_the_cap: bool,
    pub models: Vec<Examined>,
}

/// Decided: a reading starts only when the most that it can cost still fits under the cap, so the cap is never passed. The
/// price is that a run can stop with some money left.
pub async fn run(config: &Config) -> Report {
    let cap = config.most_cost_usd.clone().min(Decimal::from(MOST_COST));
    let mut report = Report {
        fingerprint: ask_ai::fingerprint(),
        cost_usd: Decimal::from(0),
        stopped_by_the_cap: false,
        models: Vec::new(),
    };
    for candidate in &config.candidates {
        let mut runs = Vec::new();
        'sentences: for sentence in &EXAM.sentences {
            let names = names_of(&sentence.shop);
            let found = names.find(&sentence.sentence);
            let cut = cut(&sentence.sentence, &found.lists()).expect("a sentence of a usual length");
            let request = ask_ai::request(&cut, &found);
            for _ in 0..REPEATS {
                if &report.cost_usd + candidate.most_cost(&request) > cap {
                    report.stopped_by_the_cap = true;
                    break 'sentences;
                }
                let started = Instant::now();
                let (answer, cost) = candidate.read(&request).await;
                let took_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
                report.cost_usd += &cost;
                let (gave, error) = match answer {
                    Ok(answer) => gave(sentence, &cut, &names, &found, &answer),
                    Err(error) => (Gave::Nothing, Some(error.class())),
                };
                runs.push(Run {
                    sentence: sentence.no,
                    has_to_ask: !sentence.asks.is_empty(),
                    gave,
                    error,
                    took_ms,
                    cost_usd: cost,
                });
            }
        }
        let score = Score::of(&runs);
        let line = score.passed.then(|| Passed {
            kind: candidate.kind.as_str().to_owned(),
            model_id: candidate.model_id.clone(),
            fingerprint: report.fingerprint.clone(),
            runs: score.runs,
            wrong: score.wrong,
        });
        report.models.push(Examined {
            kind: candidate.kind.as_str(),
            model_id: candidate.model_id.clone(),
            score,
            line,
            runs,
        });
        if report.stopped_by_the_cap {
            break;
        }
    }
    report
}

/// The people and places of a made-up shop. Each name is its own ID.
fn names_of(shop: &str) -> Names<&'static str> {
    let people = EXAM.people.get(shop).expect("each shop of the exam has people");
    let place = |id: &'static str, sort: PlaceSort| Place {
        id,
        name: id.to_owned(),
        sort,
    };
    Names {
        people: people.iter().map(|name| (name.as_str(), name.clone())).collect(),
        places: vec![
            place(DRAWER, PlaceSort::Drawer),
            place(BOX_AT_HOME, PlaceSort::Box),
            place("gcash", PlaceSort::Wallet),
            place("bank", PlaceSort::Bank),
        ],
        costs: cost_words::listed(),
    }
}

/// What a run gave, against what the file says.
///
/// Decided: a blank that the file does not have is wrong also beside an open number, because the answer of the person to
/// that number would save it. The account does not count: the door chooses it. The price is a stricter exam.
fn gave(
    sentence: &Sentence,
    cut: &Cut,
    names: &Names<&'static str>,
    found: &Found<&'static str>,
    answer: &Answer,
) -> (Gave, Option<&'static str>) {
    let Ok(checked) = check(cut, &found.lists(), answer) else {
        return (Gave::Nothing, Some("does_not_fit"));
    };
    let card = Card::of(cut, names, found, &checked);
    let mut expected: Vec<&Expected> = sentence.blanks.iter().collect();
    let all_expected = card.filled.iter().all(|(amount, goes)| {
        let at = expected.iter().position(|expected| expected.is(amount, goes));
        at.map(|at| expected.swap_remove(at)).is_some()
    });
    let is_in = |shown: &[String], expected: &[String]| shown.iter().all(|number| expected.contains(number));
    let nothing_is_lost = is_in(&card.not_money, &sentence.not_money) && is_in(&card.taken_back, &sentence.taken_back);
    let gave = if !all_expected || !nothing_is_lost {
        Gave::Wrong
    } else if card.may_be_saved() {
        Gave::Straight
    } else {
        Gave::Asked
    };
    (gave, None)
}

impl Expected {
    fn is(&self, amount: &Decimal, goes: &Goes<&'static str>) -> bool {
        let person = self.person.as_deref();
        let place = self.place.as_deref().filter(|place| *place != DRAWER);
        let is_person = |who: Option<&Who<&'static str>>| match who {
            None => person.is_none() && self.new_person.is_none(),
            Some(Who::Known(name)) => person == Some(*name),
            Some(Who::New(name)) => self.new_person.as_deref() == Some(name),
        };
        let is_here = match goes {
            Goes::DrawerNow => self.goes_to == "drawer_now",
            Goes::PaidOut { what, person, from } => {
                self.goes_to == "paid_out" && self.says(what) && is_person(person.as_ref()) && place == *from
            }
            Goes::WalletIn { place: to } => self.goes_to == "wallet_in" && place == Some(*to),
            Goes::NotPaid { person } => self.goes_to == "not_paid" && is_person(Some(person)),
            Goes::OldDebtPaid { person, place: to } => {
                self.goes_to == "old_debts_paid" && is_person(Some(person)) && place == *to
            }
            Goes::ITook => self.goes_to == "i_took",
            Goes::StaysForTomorrow => self.goes_to == "stays_for_tomorrow",
            Goes::SaidTotal => self.goes_to == "said_total",
            Goes::CostTotal { what, person, from } => {
                let who = person.map(Who::Known);
                self.goes_to == "cost_total"
                    && self.says(what)
                    && is_person(who.as_ref())
                    && self.place.as_deref() == Some(*from)
            }
        };
        is_here && money_as_typed(&self.amount) == money_as_typed(amount)
    }

    /// Whether these words have all the words of the cost. An answer can point at one word more, such as "ng".
    fn says(&self, what: &str) -> bool {
        let words: Vec<String> = what.split_whitespace().map(str::to_lowercase).collect();
        let mut expected = self.what.as_deref().unwrap_or_default().split_whitespace();
        expected.all(|word| words.contains(&word.to_lowercase()))
    }
}
