//! A model with made-up answers: it knows the sentences of exam/evening/sentences.json and points at the short lists that
//! the request has. No test asks a real provider.

#![allow(dead_code, reason = "each test file uses a part of it")]

use std::sync::LazyLock;

use app::models::{encrypt_api_key, mask_api_key};
use app::tenancy::with_admin_context;
use laravel::db;
use laravel::foundation::Application;
use laravel::http::client::{self, HttpFake, Request};
use laravel::str::{self, Uuid};
use serde_json::{Value, json};

pub const MODEL: &str = "made-up-words";
pub const KEY: &str = "sk-test-words-0123456789abcdefWXYZ";
pub const URL: &str = "api.openai.com/v1/chat/completions";

/// A server on which the made-up model may read a sentence.
pub fn words_on() -> Application {
    app::testing::configure()
        .with_env("BOOKS_EVENING_WORDS_TEST_MODEL", format!("openai:{MODEL}"))
        .create()
}

static EXAM: LazyLock<Value> =
    LazyLock::new(|| serde_json::from_str(include_str!("../../exam/evening/sentences.json")).expect("the exam"));

pub fn sentence(no: usize) -> &'static str {
    EXAM["sentences"][no - 1]["sentence"].as_str().expect("a sentence")
}

/// What the request has for the model: the pieces and the short lists.
pub fn sent(request: &Request) -> Value {
    let content = &request.data()["messages"][1]["content"];
    let text = content.as_str().or_else(|| content[0]["text"].as_str());
    serde_json::from_str(text.expect("the text of the request")).expect("JSON")
}

fn joined(pieces: &Value) -> String {
    let text = |piece: &Value| match piece {
        Value::String(mark) => mark.clone(),
        piece => piece
            .as_object()
            .expect("a piece")
            .values()
            .map(|text| text.as_str().unwrap())
            .collect(),
    };
    pieces.as_array().expect("pieces").iter().map(text).collect()
}

fn without_spaces(text: &str) -> String {
    text.split_whitespace().collect()
}

/// The right answer about one of the 40 sentences, for the short lists of this request.
pub fn right_answer(request: &Request) -> Value {
    let sent = sent(request);
    let asked = without_spaces(&joined(&sent["pieces"]));
    let all = EXAM["sentences"].as_array().expect("sentences");
    let sentence = all
        .iter()
        .find(|one| without_spaces(one["sentence"].as_str().unwrap()) == asked);
    let sentence = sentence.unwrap_or_else(|| panic!("no answer about {asked}"));
    let mut answer = sentence["answer"].clone();
    let shop = sentence["shop"].as_str().unwrap();
    for line in answer["lines"].as_array_mut().unwrap() {
        line.as_object_mut().unwrap().remove("account");
        for (field, all, short) in [
            ("person", &EXAM["people"][shop], &sent["people"]),
            ("place", &EXAM["places"], &sent["places"]),
        ] {
            let Some(name) = line[field].as_str() else {
                continue;
            };
            let position: usize = name[1..].parse().unwrap();
            let listed = all[position - 1].as_str().unwrap();
            match (name_in(short, listed), field) {
                (Some(name), _) => line[field] = json!(name),
                // This business does not have the person yet.
                (None, "person") => {
                    line[field] = Value::Null;
                    line["person_words"] = json!([word_in(&sent["pieces"], listed)]);
                }
                (None, _) => panic!("{listed} is not in {short}"),
            }
        }
    }
    answer
}

/// The name of a line in a short list of the request, where the words of the sentence stand for this person or place.
fn name_in(short: &Value, listed: &str) -> Option<String> {
    let same = |words: &str| {
        let words = words
            .to_lowercase()
            .replace("bangko", "bank")
            .replace("g-cash", "gcash");
        words.split(' ').any(|word| word == listed.to_lowercase())
    };
    let lines = short.as_array().expect("a short list").iter();
    let mut names = lines.flat_map(|line| line.as_object().unwrap());
    names
        .find(|(_, words)| same(words.as_str().unwrap()))
        .map(|(name, _)| name.clone())
}

fn word_in(pieces: &Value, word: &str) -> String {
    let pieces = pieces.as_array().expect("pieces").iter().filter_map(Value::as_object);
    let mut pieces = pieces.flatten().filter(|(_, text)| *text == word);
    pieces.next().expect("a word of the sentence").0.clone()
}

pub fn reply(content: &str) -> Value {
    json!({
        "choices": [{ "message": { "role": "assistant", "content": content } }],
        "usage": { "prompt_tokens": 1_800, "completion_tokens": 400 },
    })
}

/// A model that answers every sentence of the exam in the right way.
pub fn right_model() -> HttpFake {
    client::fake()
        .with(URL, |request: &Request| reply(&right_answer(request).to_string()))
        .prevent_stray_requests()
}

/// A model that gives this answer to everything.
pub fn model_that_says(answer: &Value) -> HttpFake {
    client::fake()
        .with(URL, reply(&answer.to_string()))
        .prevent_stray_requests()
}

/// Gives the business one model for texts. It costs 0.50 for a million tokens in and 2.00 for a million tokens out.
pub async fn add_model(workspace_id: Uuid, model_id: &str) -> laravel::Result<()> {
    let (connection, model, default) = (str::uuid(), str::uuid(), str::uuid());
    let (encrypted, mask) = (encrypt_api_key(KEY)?, mask_api_key(KEY));
    with_admin_context(async move || {
        db::query!(
            "INSERT INTO ai_connections
                 (id, workspace_id, kind, label, api_key_encrypted, key_mask, supports_json_schema)
             VALUES ({connection}, {workspace_id}, 'openai', 'OpenAI', {encrypted}, {mask}, true)"
        )
        .insert()
        .await?;
        db::query!(
            "INSERT INTO ai_models
                 (id, workspace_id, connection_id, model_id, capabilities, input_price_per_mtok, output_price_per_mtok)
             VALUES ({model}, {workspace_id}, {connection}, {model_id}, '[\"text\"]'::jsonb, 0.5, 2)"
        )
        .insert()
        .await?;
        db::query!(
            "INSERT INTO ai_capability_defaults (id, workspace_id, capability, model_ids)
             VALUES ({default}, {workspace_id}, 'text', jsonb_build_array({model}::uuid))"
        )
        .insert()
        .await?;
        Ok(())
    })
    .await
}

/// How many calls to a model this business has made.
pub async fn calls(workspace_id: Uuid) -> laravel::Result<i64> {
    let calls = with_admin_context(async move || {
        db::query!("SELECT COUNT(*) FROM ai_invocations WHERE workspace_id = {workspace_id} AND task = 'evening_words'")
            .scalar()
            .await
    });
    Ok(calls.await?.unwrap_or_default())
}
