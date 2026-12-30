use app::ai::providers::{self, HttpAttempts, ProviderTarget};
use app::ai::{AiError, DecisionRequest};
use app::models::{AiCapability, AiProviderKind};
use laravel::foundation::Application;
use laravel::http::client::{self, Request};
use serde_json::{Value, json};
use typesafe_sdk::{NoulCriteria, Question};

const FAKE_KEY: &str = "sk-test-0123456789abcdefWXYZ";

fn target(kind: AiProviderKind, base_url: &'static str, model_id: &'static str) -> ProviderTarget<'static> {
    ProviderTarget {
        kind,
        base_url,
        api_key: FAKE_KEY,
        model_id,
        supports_json_schema: true,
        max_http_attempts: 1,
        budget: None,
        attempts: HttpAttempts::default(),
    }
}

fn gemini(model_id: &'static str) -> ProviderTarget<'static> {
    target(
        AiProviderKind::Gemini,
        "https://generativelanguage.googleapis.com/v1beta",
        model_id,
    )
}

fn openai() -> ProviderTarget<'static> {
    target(AiProviderKind::OpenAi, "https://api.openai.com/v1", "gpt-6-luna")
}

fn request() -> DecisionRequest {
    DecisionRequest::new(vec![json!({ "description": "Meralco bill" })])
        .question(
            "category",
            Question::choice(
                "Which category fits?",
                [("utilities", Some("Power and water".into())), ("rent", None)],
            ),
        )
        .question(
            "is_bill",
            Question::Noul {
                instructions: Some("Is this a bill?".into()),
                criteria: Some(NoulCriteria::default().yes("Money is owed")),
            },
        )
        .question(
            "urgency",
            Question::Score {
                instructions: Some("How urgent is it?".into()),
                criteria: vec!["Can wait".into(), "Due now".into()],
            },
        )
        .image("image/png", vec![1, 2, 3])
}

fn assert_answers(reply: &providers::ProviderDecisionReply) {
    let answers = json!(reply.response)["answers"].clone();
    assert_eq!(answers["category"]["choice"], "utilities");
    assert_eq!(
        answers["category"]["probabilities"],
        json!({ "utilities": 0.9, "rent": 0.1 })
    );
    assert_eq!(answers["is_bill"]["noul"], 0.97);
    assert_eq!(answers["urgency"]["score"], 0.8);
    assert_eq!(answers["urgency"]["legend"], json!({ "0": "Can wait", "1": "Due now" }));
    assert_eq!(answers["urgency"]["probabilities"], json!({ "0": 0.2, "1": 0.8 }));
    assert_eq!((reply.tokens_in, reply.tokens_out), (Some(140), Some(0)));
}

#[laravel::test]
async fn gemini_decision_models_answer_through_the_decisions_api(_app: Application) -> laravel::Result<()> {
    let http = client::fake()
        .with(
            "generativelanguage.googleapis.com/v1beta/decisions",
            json!({
                "answers": {
                    "category": {
                        "type": "choice", "choice": "utilities", "confidence": 0.9,
                        "probabilities": { "utilities": 0.9, "rent": 0.1 }
                    },
                    "is_bill": { "type": "noul", "noul": 0.97, "confidence": 0.97 },
                    "urgency": {
                        "type": "score", "score": 0.8, "confidence": 0.7,
                        "legend": { "0": "Can wait", "1": "Due now" },
                        "probabilities": { "0": 0.2, "1": 0.8 }
                    }
                },
                "usage": { "total_input_tokens": 140, "total_output_tokens": 0, "total_tokens": 140 }
            }),
        )
        .prevent_stray_requests();

    let reply = providers::decide(&gemini("models/gemini-decision-2"), &request())
        .await
        .unwrap();
    assert_answers(&reply);
    http.assert_sent(|request: &Request| {
        request.has_header("x-goog-api-key", FAKE_KEY)
            && request.data()
                == json!({
                    "model": "gemini-decision-2",
                    "input": [
                        { "type": "text", "text": r#"[{"description":"Meralco bill"}]"# },
                        { "type": "image", "mime_type": "image/png", "data": "AQID" }
                    ],
                    "questions": {
                        "category": {
                            "type": "choice",
                            "instructions": "Which category fits?",
                            "criteria": { "utilities": "Power and water", "rent": "" }
                        },
                        "is_bill": {
                            "type": "noul",
                            "instructions": "Is this a bill?",
                            "criteria": { "true_description": "Money is owed" }
                        },
                        "urgency": {
                            "type": "score",
                            "instructions": "How urgent is it?",
                            "criteria": ["Can wait", "Due now"]
                        }
                    }
                })
    });
    Ok(())
}

#[laravel::test]
async fn gpt_6_luna_answers_through_the_decisions_api(_app: Application) -> laravel::Result<()> {
    let http = client::fake()
        .with(
            "api.openai.com/v1/decisions",
            json!({
                "answers": [
                    {
                        "type": "choice", "name": "category", "choice": "utilities", "confidence": 0.9,
                        "probabilities": [
                            { "value": "utilities", "probability": 0.9 },
                            { "value": "rent", "probability": 0.1 }
                        ]
                    },
                    { "type": "predicate", "name": "is_bill", "probability": 0.97 },
                    {
                        "type": "score", "name": "urgency", "score": 0.8, "confidence": 0.7,
                        "probabilities": [
                            { "value": 0, "label": "0", "probability": 0.2 },
                            { "value": 1, "label": "1", "probability": 0.8 }
                        ]
                    }
                ],
                "usage": { "input_tokens": 140, "output_tokens": 0 }
            }),
        )
        .prevent_stray_requests();

    let reply = providers::decide(&openai(), &request()).await.unwrap();
    assert_answers(&reply);
    http.assert_sent(|request: &Request| {
        request.has_header("authorization", &format!("Bearer {FAKE_KEY}"))
            && request.data()
                == json!({
                    "model": "gpt-6-luna",
                    "input": [{ "role": "user", "content": [
                        { "type": "input_json", "data": [{ "description": "Meralco bill" }] },
                        { "type": "input_image", "image_url": "data:image/png;base64,AQID" }
                    ] }],
                    "questions": [
                        {
                            "type": "choice",
                            "name": "category",
                            "instructions": "Which category fits?",
                            "choices": [
                                { "value": "utilities", "description": "Power and water" },
                                { "value": "rent" }
                            ]
                        },
                        {
                            "type": "predicate",
                            "name": "is_bill",
                            "instructions": "Is this a bill?\nTrue means: Money is owed"
                        },
                        {
                            "type": "score",
                            "name": "urgency",
                            "instructions": "How urgent is it?",
                            "levels": [
                                { "label": "0", "description": "Can wait" },
                                { "label": "1", "description": "Due now" }
                            ]
                        }
                    ]
                })
    });
    Ok(())
}

#[laravel::test]
async fn a_malformed_decision_reply_is_an_error(_app: Application) -> laravel::Result<()> {
    let replies: [Value; 2] = [json!({ "answers": "none" }), json!({})];
    for reply in replies {
        let _http = client::fake().with("*", reply).prevent_stray_requests();
        for target in [gemini("gemini-decision-2"), openai()] {
            let error = providers::decide(&target, &request()).await.unwrap_err();
            assert_eq!(error, AiError::SchemaInvalid);
        }
    }
    Ok(())
}

#[laravel::test]
async fn a_question_with_more_than_255_options_is_never_sent(_app: Application) -> laravel::Result<()> {
    let http = client::fake().prevent_stray_requests();
    let options = (0..256).map(|number| (format!("acct_{number}"), None));
    let request = DecisionRequest::new("Meralco bill").question("account", Question::choice("Which account?", options));
    for target in [gemini("gemini-decision-2"), openai()] {
        assert_eq!(
            providers::decide(&target, &request).await.unwrap_err(),
            AiError::Unsupported
        );
    }
    http.assert_nothing_sent();
    Ok(())
}

#[laravel::test]
async fn input_that_google_blocks_counts_as_declined(_app: Application) -> laravel::Result<()> {
    let _http = client::fake()
        .with(
            "generativelanguage.googleapis.com/*",
            client::response()
                .status(400)
                .json(json!({ "error": { "code": "safety", "message": "Request blocked." } })),
        )
        .prevent_stray_requests();
    let error = providers::decide(&gemini("gemini-decision-2"), &request())
        .await
        .unwrap_err();
    assert_eq!(error, AiError::Refused);
    Ok(())
}

#[test]
fn only_models_with_a_decisions_api_are_asked_to_decide() {
    use AiCapability::{Decision, Text, Vision};
    use AiProviderKind::{Gemini, OpenAi, OpenAiCompatible};

    let work =
        |kind, model_id| [Text, Vision, Decision].map(|capability| providers::serves(kind, model_id, capability));
    assert_eq!(work(Gemini, "gemini-decision-2"), [false, false, true]);
    assert_eq!(work(Gemini, "gemini-2.5-flash"), [true, true, false]);
    assert_eq!(work(OpenAi, "gpt-6-luna"), [true, true, true]);
    assert_eq!(work(OpenAi, "gpt-6.1-sol"), [true, true, false]);
    assert_eq!(work(OpenAiCompatible, "openai/gpt-6-luna"), [true, true, false]);
}
