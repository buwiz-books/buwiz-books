use app::assistant::plan::{
    MatchSource, PlanningCatalog, RouteDecision, ScopeChoice, TurnInput, UnavailableReason, route_books_turn,
    route_turn,
};
use app::assistant::tmp::{Approval, Effect, EvidenceKind, Risk, books_registry};
use app::models::WorkspaceRole;
use serde_json::json;

#[test]
fn planning_catalog_projects_only_eligible_f3_operations_with_no_second_catalog() {
    // Production stays preview-only: empty eligible set -> no planning schema.
    for role in [
        WorkspaceRole::Owner,
        WorkspaceRole::Admin,
        WorkspaceRole::Accountant,
        WorkspaceRole::Bookkeeper,
        WorkspaceRole::Viewer,
    ] {
        let prod = PlanningCatalog::for_role(role, false);
        assert!(prod.is_empty(), "production must stay preview-only for {role:?}");
        assert!(prod.json_schema(&[]).is_none());
    }

    // Viewer is denied even when local pilot is enabled.
    let viewer = PlanningCatalog::for_role(WorkspaceRole::Viewer, true);
    assert!(viewer.is_empty());
    assert!(viewer.json_schema(&[]).is_none());

    // Local pilot projects only the two verified F3 activity reads for permitted roles.
    for role in [
        WorkspaceRole::Owner,
        WorkspaceRole::Admin,
        WorkspaceRole::Accountant,
        WorkspaceRole::Bookkeeper,
    ] {
        let catalog = PlanningCatalog::for_role(role, true);
        let ids: Vec<&str> = catalog.operations().iter().map(|op| op.id.as_str()).collect();
        assert_eq!(ids, vec!["ledger.account_activity", "accounts.category_activity"]);
        assert!(catalog.get("reports.profit_and_loss").is_none());
        assert!(catalog.get("analysis.compare").is_none());
        assert!(catalog.get("migration.blockers").is_none());
    }
}

#[test]
fn fixture_operations_enforce_read_only_low_risk_and_evidence_gates() {
    let base = books_registry().get("ledger.account_activity").unwrap().clone();

    let mut prod_ready = base.clone();
    prod_ready.preview_only = false;
    prod_ready.verified = true;
    prod_ready.enabled = true;
    prod_ready.evidence = vec![EvidenceKind::ParityTest, EvidenceKind::HumanReview];

    let mut missing_human_review = prod_ready.clone();
    missing_human_review.evidence = vec![EvidenceKind::ParityTest];

    let mut disabled = prod_ready.clone();
    disabled.enabled = false;

    let mut draft_write = prod_ready.clone();
    draft_write.effect = Effect::DraftWrite;
    draft_write.approval = Approval::Required;

    let mut high_risk = prod_ready.clone();
    high_risk.risk = Risk::High;
    high_risk.approval = Approval::Required;

    let mut unverified = prod_ready.clone();
    unverified.verified = false;

    // Only prod_ready survives in production mode.
    let prod_catalog = PlanningCatalog::from_operations(
        &[
            prod_ready.clone(),
            missing_human_review.clone(),
            disabled.clone(),
            draft_write.clone(),
            high_risk.clone(),
            unverified.clone(),
        ],
        WorkspaceRole::Owner,
        false,
    );
    assert_eq!(prod_catalog.operations().len(), 1);
    assert_eq!(prod_catalog.operations()[0].id, "ledger.account_activity");

    // Disabled, write, high-risk, and unverified operations are excluded even in local pilot.
    let excluded_catalog = PlanningCatalog::from_operations(
        &[disabled, draft_write, high_risk, unverified],
        WorkspaceRole::Owner,
        true,
    );
    assert!(excluded_catalog.is_empty());
    assert!(excluded_catalog.json_schema(&[]).is_none());
}

#[test]
fn planning_schema_is_strict_narrow_and_excludes_model_supplied_ids_or_totals() {
    let catalog = PlanningCatalog::for_role(WorkspaceRole::Accountant, true);

    let without_scope = catalog.json_schema(&[]).expect("eligible catalog builds schema");
    assert_eq!(without_scope["additionalProperties"], json!(false));
    assert_eq!(without_scope["required"], json!(["kind", "operation", "hints"]));
    assert_eq!(
        without_scope["properties"]["kind"]["enum"],
        json!(["propose", "clarify", "unsupported"])
    );
    assert_eq!(
        without_scope["properties"]["operation"]["enum"],
        json!(["ledger.account_activity", "accounts.category_activity", null])
    );

    let hint_item = &without_scope["properties"]["hints"]["items"];
    assert_eq!(hint_item["additionalProperties"], json!(false));
    assert_eq!(hint_item["required"], json!(["field", "source", "text"]));
    assert_eq!(
        hint_item["properties"]["field"]["enum"],
        json!(["account", "category", "include_children", "period", "status"])
    );
    assert_eq!(hint_item["properties"]["source"]["enum"], json!(["question"]));

    // With opaque scope choices, source allows "scope" without leaking raw IDs or filters.
    let scope = [ScopeChoice::new("view:current", "Current view")];
    let with_scope = catalog.json_schema(&scope).expect("eligible catalog builds schema");
    assert_eq!(
        with_scope["properties"]["hints"]["items"]["properties"]["source"]["enum"],
        json!(["question", "scope"])
    );

    // Schema must never allow model-supplied totals, links, permissions, or approvals.
    let serialized = with_scope.to_string();
    for forbidden in [
        "amount",
        "total",
        "url",
        "link",
        "permission",
        "approved",
        "sql",
        "command",
    ] {
        assert!(
            !serialized.contains(forbidden),
            "planning schema must not expose '{forbidden}'"
        );
    }
}

#[test]
fn explicit_and_exact_matches_bypass_inference_and_report_missing_context() {
    let role = WorkspaceRole::Accountant;

    // Explicit operation by ID, slash, and label with no context -> Direct with missing required fields.
    for key in [
        "ledger.account_activity",
        "/activity",
        "Account activity",
        "!Account activity",
    ] {
        let decision = route_books_turn(
            role,
            true,
            &TurnInput {
                explicit_operation: Some(key),
                ..Default::default()
            },
        );
        assert!(!decision.requires_provider());
        assert_eq!(
            decision,
            RouteDecision::Direct {
                operation_id: "ledger.account_activity".to_string(),
                metric_version: 1,
                source: MatchSource::Explicit,
                missing_fields: vec!["account".to_string(), "period".to_string()],
            }
        );
    }

    // Exact phrase match in ordinary chat bypasses inference.
    for phrase in [
        "Account Activity?",
        "  total transactions  ",
        "Category TOTAL!",
        "/category",
    ] {
        let decision = route_books_turn(
            role,
            true,
            &TurnInput {
                question: phrase,
                ..Default::default()
            },
        );
        assert!(!decision.requires_provider());
        assert!(matches!(decision, RouteDecision::Direct { .. }));
    }

    // Partial provided fields leave only the remaining missing field.
    let provided = vec!["account".to_string()];
    let partial = route_books_turn(
        role,
        true,
        &TurnInput {
            question: "account activity",
            provided_fields: &provided,
            ..Default::default()
        },
    );
    assert_eq!(
        partial,
        RouteDecision::Direct {
            operation_id: "ledger.account_activity".to_string(),
            metric_version: 1,
            source: MatchSource::ExactPhrase,
            missing_fields: vec!["period".to_string()],
        }
    );

    // An opaque scope choice satisfies @view-defaulted fields without calling a provider.
    let scope = [ScopeChoice::new("view:current", "Current Ledger view")];
    let scoped = route_books_turn(
        role,
        true,
        &TurnInput {
            question: "category activity",
            scope_choices: &scope,
            ..Default::default()
        },
    );
    assert_eq!(
        scoped,
        RouteDecision::Direct {
            operation_id: "accounts.category_activity".to_string(),
            metric_version: 1,
            source: MatchSource::ExactPhrase,
            missing_fields: vec![],
        }
    );
}

#[test]
fn ambiguous_queries_return_only_eligible_candidates_without_calling_provider() {
    for query in ["activity", "total"] {
        let decision = route_books_turn(
            WorkspaceRole::Owner,
            true,
            &TurnInput {
                question: query,
                ..Default::default()
            },
        );
        assert!(!decision.requires_provider());
        assert_eq!(
            decision,
            RouteDecision::Ambiguous {
                candidates: vec![
                    "ledger.account_activity".to_string(),
                    "accounts.category_activity".to_string(),
                ],
            }
        );
    }

    // Two eligible operations sharing an exact intent phrase never silently pick one.
    let mut op_a = books_registry().get("ledger.account_activity").unwrap().clone();
    op_a.intent.push("monthly summary".to_string());
    let mut op_b = books_registry().get("accounts.category_activity").unwrap().clone();
    op_b.intent.push("monthly summary".to_string());

    let decision = route_turn(
        &[op_a, op_b],
        WorkspaceRole::Owner,
        true,
        &TurnInput {
            question: "monthly summary",
            ..Default::default()
        },
    );
    assert!(!decision.requires_provider());
    assert_eq!(
        decision,
        RouteDecision::Ambiguous {
            candidates: vec![
                "ledger.account_activity".to_string(),
                "accounts.category_activity".to_string(),
            ],
        }
    );
}

#[test]
fn multi_intent_turns_do_not_drop_an_operation_or_leak_denied_operations() {
    let both_eligible = route_books_turn(
        WorkspaceRole::Owner,
        true,
        &TurnInput {
            question: "Show account activity and category activity for December",
            ..Default::default()
        },
    );
    assert!(!both_eligible.requires_provider());
    assert_eq!(
        both_eligible,
        RouteDecision::MultiIntent {
            candidates: vec![
                "ledger.account_activity".to_string(),
                "accounts.category_activity".to_string(),
            ],
        }
    );

    // One eligible + one preview-only operation: do not silently run just the first.
    let mixed_eligibility = route_books_turn(
        WorkspaceRole::Owner,
        true,
        &TurnInput {
            question: "Show account activity and profit and loss for December",
            ..Default::default()
        },
    );
    assert!(!mixed_eligibility.requires_provider());
    assert_eq!(
        mixed_eligibility,
        RouteDecision::MultiIntent {
            candidates: vec!["ledger.account_activity".to_string()],
        }
    );

    // Bookkeeper lacks ManageMigration: never leak migration.blockers in candidates.
    let mixed_permission = route_books_turn(
        WorkspaceRole::Bookkeeper,
        true,
        &TurnInput {
            question: "Show account activity and what blocks migration",
            ..Default::default()
        },
    );
    assert!(!mixed_permission.requires_provider());
    assert_eq!(
        mixed_permission,
        RouteDecision::MultiIntent {
            candidates: vec!["ledger.account_activity".to_string()],
        }
    );
}

#[test]
fn excluded_preview_mutating_empty_and_attachment_turns_fail_closed_without_provider() {
    let role = WorkspaceRole::Owner;

    // Preview-only operations stay unavailable with 0 provider calls.
    for (query, expected_id) in [
        ("profit and loss", "reports.profit_and_loss"),
        ("Compare periods for Q4", "analysis.compare"),
        ("What was the largest expense in December?", "ledger.largest_expense"),
        ("Show review exceptions", "exceptions.summary"),
    ] {
        let decision = route_books_turn(
            role,
            true,
            &TurnInput {
                question: query,
                ..Default::default()
            },
        );
        assert!(
            !decision.requires_provider(),
            "excluded op '{query}' must not call provider"
        );
        assert_eq!(
            decision,
            RouteDecision::Unavailable {
                reason: UnavailableReason::OperationNotEligible {
                    operation_id: expected_id.to_string(),
                },
            }
        );
    }

    // Mutating / elevated requests fail closed until F6 approval-gated writes.
    for write_prompt in [
        "Change this entry to utilities",
        "Delete journal JE-000012",
        "Post journal for December rent",
        "Close period October 2026",
    ] {
        let decision = route_books_turn(
            role,
            true,
            &TurnInput {
                question: write_prompt,
                ..Default::default()
            },
        );
        assert!(!decision.requires_provider());
        assert_eq!(
            decision,
            RouteDecision::Unavailable {
                reason: UnavailableReason::UnsupportedMutation,
            }
        );
    }

    // Attachments must be separated from verified calculations.
    let attached = route_books_turn(
        role,
        true,
        &TurnInput {
            question: "Show activity for Cash in Bank this month",
            has_attachments: true,
            ..Default::default()
        },
    );
    assert!(!attached.requires_provider());
    assert_eq!(attached, RouteDecision::SeparateAttachments);

    // Empty question and unknown explicit operation fail closed.
    assert_eq!(
        route_books_turn(
            role,
            true,
            &TurnInput {
                question: "   ?!  ",
                ..Default::default()
            },
        ),
        RouteDecision::Unavailable {
            reason: UnavailableReason::EmptyQuestion,
        }
    );
    assert_eq!(
        route_books_turn(
            role,
            true,
            &TurnInput {
                explicit_operation: Some("ledger.unknown_op"),
                ..Default::default()
            },
        ),
        RouteDecision::Unavailable {
            reason: UnavailableReason::UnknownOperation,
        }
    );
}

#[test]
fn denied_access_and_production_empty_set_never_call_provider() {
    // Viewer is always denied across all entry paths.
    for input in [
        TurnInput {
            question: "account activity",
            ..Default::default()
        },
        TurnInput {
            question: "How much moved through BDO checking this month?",
            ..Default::default()
        },
        TurnInput {
            explicit_operation: Some("ledger.account_activity"),
            ..Default::default()
        },
        TurnInput {
            question: "account activity",
            has_attachments: true,
            ..Default::default()
        },
    ] {
        let decision = route_books_turn(WorkspaceRole::Viewer, true, &input);
        assert!(!decision.requires_provider());
        assert_eq!(decision, RouteDecision::Denied);
    }

    // Bookkeeper is denied ManageMigration operations.
    for input in [
        TurnInput {
            explicit_operation: Some("migration.blockers"),
            ..Default::default()
        },
        TurnInput {
            question: "/migration",
            ..Default::default()
        },
        TurnInput {
            question: "Check migration readiness for our batch",
            ..Default::default()
        },
    ] {
        let decision = route_books_turn(WorkspaceRole::Bookkeeper, true, &input);
        assert!(!decision.requires_provider());
        assert_eq!(decision, RouteDecision::Denied);
    }

    // Production (local_pilot = false) has an empty eligible set -> no provider call.
    let prod_question = route_books_turn(
        WorkspaceRole::Owner,
        false,
        &TurnInput {
            question: "How much moved through BDO checking in December?",
            ..Default::default()
        },
    );
    assert!(!prod_question.requires_provider());
    assert_eq!(
        prod_question,
        RouteDecision::Unavailable {
            reason: UnavailableReason::NoEligibleOperations,
        }
    );
}

#[test]
fn unresolved_ordinary_question_requests_one_narrow_plan_when_eligible_set_is_non_empty() {
    let scope = [ScopeChoice::new("view:current", "Current Ledger view")];
    for question in [
        "Show activity for Cash in Bank this month",
        "How much moved through BDO checking in December?",
    ] {
        let decision = route_books_turn(
            WorkspaceRole::Accountant,
            true,
            &TurnInput {
                question,
                scope_choices: &scope,
                ..Default::default()
            },
        );
        assert!(decision.requires_provider());
        match decision {
            RouteDecision::NeedsPlan { operations, schema } => {
                assert_eq!(
                    operations,
                    vec![
                        "ledger.account_activity".to_string(),
                        "accounts.category_activity".to_string(),
                    ]
                );
                assert_eq!(schema["additionalProperties"], json!(false));
                assert_eq!(
                    schema["properties"]["operation"]["enum"],
                    json!(["ledger.account_activity", "accounts.category_activity", null])
                );
            }
            other => panic!("expected NeedsPlan, got {other:?}"),
        }
    }
}
