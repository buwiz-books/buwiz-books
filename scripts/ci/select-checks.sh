#!/usr/bin/env bash
set -euo pipefail

area=${1:?usage: select-checks.sh rust|frontend BASE_SHA HEAD_SHA [LABELS] [EVENT_NAME] [REF_NAME]}
base=${2:?missing base sha}
head=${3:?missing head sha}
labels=${4:-}
event_name=${5:-pull_request}
ref_name=${6:-}

if ! git cat-file -e "$base^{commit}" 2>/dev/null; then
    base=$(git merge-base origin/main "$head" 2>/dev/null || git rev-parse "$head^" 2>/dev/null || echo "$head")
fi

if [[ "$event_name" == pull_request ]]; then
    changed=$(git diff --name-only "$base...$head")
else
    changed=$(git diff --name-only "$base" "$head")
fi

matches_any() {
    grep -Eq "$1" <<< "$changed"
}

has_label() {
    printf ' %s ' "$labels" | grep -Fq " $1 "
}

run=false
tests=false
cli=false
routes=false
reason="no relevant files changed"

case "$area" in
    rust)
        rust_impacted=false
        if matches_any '^(resources/js/components/assistant/contract\.json|Cargo\.(toml|lock)|build\.rs|rustfmt\.toml|rust-toolchain(\.toml)?|\.cargo/|lang/|src/|database/|tests/|exam/|deploy/(bin/books-(alert|backup|copy|release)|(restore(-check)?|setup)\.sh|server\.conf\.example|share/|systemd/books-(backup|release@)\.service)|\.agents/skills/impeccable-rust/(cli/|impeccable-rust)|\.github/workflows/ci\.yml|scripts/ci/)'; then
            rust_impacted=true
        fi
        if matches_any '^\.agents/skills/impeccable-rust/(cli/|impeccable-rust)'; then
            cli=true
        fi
        if [[ "$rust_impacted" == true ]] || has_label "ci: full" || has_label "ci: rust-tests"; then
            run=true
            if [[ "$rust_impacted" == true ]]; then
                reason="rust-affecting files changed"
            elif has_label "ci: full"; then
                reason="ci: full label requested verification"
            else
                reason="ci: rust-tests label requested verification"
            fi
        fi

        high_risk=false
        # tests/assistant_page_contract.rs compares contract.json with the replies of the server...
        # tests/backup_restore.rs runs the scripts that copy and check a database, and tests/words_exam.rs the sentences in
        # exam/...
        if matches_any '^(database/|tests/|src/|exam/|deploy/(bin/books-(alert|backup|copy|release)|(restore(-check)?|setup)\.sh|server\.conf\.example|share/|systemd/books-(backup|release@)\.service)|scripts/ci/install-postgres-client\.sh|resources/js/components/assistant/contract\.json)'; then
            high_risk=true
        fi

        if [[ "$run" == true ]]; then
            if [[ "$event_name" == push && "$ref_name" == main ]] || has_label "ci: full" || has_label "ci: rust-tests" || [[ "$high_risk" == true ]]; then
                tests=true
            fi
        fi

        # tests/frontend_routes.rs compares the addresses in resources/js with the routes, tests/language.rs its texts
        # with lang/, and both tests/language.rs and tests/home_screen.rs read the page from resources/views. The icons
        # and the service worker are in public/...
        if [[ "$tests" == false ]] && matches_any '^(resources/(js|views)|lang|public)/'; then
            routes=true
            if [[ "$run" == false ]]; then
                reason="only the tests that read the front end are needed"
            fi
        fi
        ;;
    frontend)
        frontend_impacted=false
        if matches_any '^(package(-lock)?\.json|tsconfig.*\.json|vite\.config\.|vitest\.config\.|lang/|resources/|public/|\.github/workflows/ci\.yml|scripts/ci/)'; then
            frontend_impacted=true
        fi
        if [[ "$frontend_impacted" == true ]] || has_label "ci: full"; then
            run=true
            if [[ "$frontend_impacted" == true ]]; then
                reason="frontend-affecting files changed"
            else
                reason="ci: full label requested verification"
            fi
        fi
        ;;
    *)
        echo "unknown area: $area" >&2
        exit 2
        ;;
esac

{
    echo "run=$run"
    echo "tests=$tests"
    echo "cli=$cli"
    echo "routes=$routes"
    echo "reason=$reason"
} >> "${GITHUB_OUTPUT:-/dev/stdout}"

if [[ -z "${GITHUB_OUTPUT:-}" ]]; then
    printf 'changed files:\n%s\n' "$changed" >&2
fi
