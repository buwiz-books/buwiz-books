#!/usr/bin/env bash
set -euo pipefail

repo_root=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
selector="$repo_root/scripts/ci/select-checks.sh"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

cd "$tmp"
git init -q
git config user.email ci-select@example.com
git config user.name 'CI Select Test'

echo base > README.md
git add README.md
git commit -qm base
base=$(git rev-parse HEAD)

echo docs > docs.md
git add docs.md
git commit -qm docs
docs=$(git rev-parse HEAD)

assert_selection() {
    local area=$1
    local from=$2
    local to=$3
    local labels=$4
    local expected_run=$5
    local expected_tests=$6
    local expected_cli=${7:-false}
    local expected_routes=${8:-false}
    local event_name=${9:-pull_request}
    local ref_name=${10:-test-branch}

    local out actual_run actual_tests actual_cli actual_routes
    out=$(env -u GITHUB_OUTPUT "$selector" "$area" "$from" "$to" "$labels" "$event_name" "$ref_name" 2>/dev/null)
    actual_run=$(printf '%s\n' "$out" | sed -n 's/^run=//p')
    actual_tests=$(printf '%s\n' "$out" | sed -n 's/^tests=//p')
    actual_cli=$(printf '%s\n' "$out" | sed -n 's/^cli=//p')
    actual_routes=$(printf '%s\n' "$out" | sed -n 's/^routes=//p')

    if [[ "$actual_run" != "$expected_run" || "$actual_tests" != "$expected_tests" || "$actual_cli" != "$expected_cli" || "$actual_routes" != "$expected_routes" ]]; then
        echo "selection mismatch for $area labels='$labels' event=$event_name ref=$ref_name: expected run=$expected_run tests=$expected_tests cli=$expected_cli routes=$expected_routes, got run=$actual_run tests=$actual_tests cli=$actual_cli routes=$actual_routes" >&2
        return 1
    fi
}

assert_selection rust "$base" "$docs" '' false false
assert_selection frontend "$base" "$docs" '' false false
assert_selection rust "$base" "$docs" 'ci: full' true true
assert_selection frontend "$base" "$docs" 'ci: full' true false
assert_selection rust "$base" "$docs" 'ci: rust-tests' true true
assert_selection frontend "$base" "$docs" 'ci: rust-tests' false false

echo 'max_width = 120' > rustfmt.toml
git add rustfmt.toml
git commit -qm rust-low-risk
rust_low=$(git rev-parse HEAD)

assert_selection rust "$docs" "$rust_low" '' true false
assert_selection frontend "$docs" "$rust_low" '' false false
assert_selection rust "$docs" "$rust_low" 'ci: rust-tests' true true

mkdir tests
echo '# test-only fixture' > tests/invariants.rs
git add tests/invariants.rs
git commit -qm rust-high-risk
rust_high=$(git rev-parse HEAD)

assert_selection rust "$rust_low" "$rust_high" '' true true

mkdir -p src/http src/routes src/ai
echo '// handler' > src/http/handlers.rs
echo '// routes' > src/routes/web.rs
echo '// ai' > src/ai/mod.rs
git add src/http/handlers.rs src/routes/web.rs src/ai/mod.rs
git commit -qm production-src
production_src=$(git rev-parse HEAD)

assert_selection rust "$rust_high" "$production_src" '' true true

mkdir -p resources/js
echo 'export const ui = true;' > resources/js/app.js
git add resources/js/app.js
git commit -qm frontend
frontend=$(git rev-parse HEAD)

# The route and language tests read resources/js, so they run without the rest of the Rust checks...
assert_selection rust "$production_src" "$frontend" '' false false false true
assert_selection rust "$production_src" "$frontend" 'ci: rust-tests' true true
assert_selection rust "$rust_high" "$frontend" '' true true
assert_selection rust "$production_src" "$frontend" '' false false false true push main
assert_selection rust "$rust_high" "$frontend" '' true true false false push main
assert_selection frontend "$production_src" "$frontend" '' true false

mkdir lang
echo '{}' > lang/fil.json
git add lang/fil.json
git commit -qm texts
texts=$(git rev-parse HEAD)

assert_selection rust "$frontend" "$texts" '' true false false true
assert_selection rust "$frontend" "$texts" '' true true false false push main
assert_selection frontend "$frontend" "$texts" '' true false

mkdir public
echo '// worker' > public/sw.js
git add public/sw.js
git commit -qm public
public=$(git rev-parse HEAD)

assert_selection rust "$texts" "$public" '' false false false true
assert_selection frontend "$texts" "$public" '' true false

mkdir -p resources/views
echo '<html></html>' > resources/views/app.html
git add resources/views/app.html
git commit -qm views
views=$(git rev-parse HEAD)

assert_selection rust "$public" "$views" '' false false false true
assert_selection frontend "$public" "$views" '' true false

mkdir -p resources/css
echo ':root {}' > resources/css/app.css
git add resources/css/app.css
git commit -qm styles
styles=$(git rev-parse HEAD)

assert_selection rust "$views" "$styles" '' false false
assert_selection frontend "$views" "$styles" '' true false

mkdir -p .agents/skills/impeccable-rust/cli/src
echo 'fn main() {}' > .agents/skills/impeccable-rust/cli/src/main.rs
git add .agents/skills/impeccable-rust/cli/src/main.rs
git commit -qm vendored-cli
vendored_cli=$(git rev-parse HEAD)

assert_selection rust "$styles" "$vendored_cli" '' true false true
assert_selection rust "$production_src" "$vendored_cli" '' true false true true
assert_selection rust "$production_src" "$vendored_cli" '' true true true false push main
assert_selection frontend "$styles" "$vendored_cli" '' false false

echo '#!/usr/bin/env bash' > .agents/skills/impeccable-rust/impeccable-rust
git add .agents/skills/impeccable-rust/impeccable-rust
git commit -qm vendored-cli-wrapper
vendored_wrapper=$(git rev-parse HEAD)

assert_selection rust "$vendored_cli" "$vendored_wrapper" '' true false true
assert_selection frontend "$vendored_cli" "$vendored_wrapper" '' false false

# The list of changed files is larger than a pipe holds, and the first path already selects the checks...
long_name=$(printf 'n%.0s' {1..200})
large_dir="resources/js/$long_name/$long_name/$long_name/$long_name"
mkdir -p database "$large_dir"
echo '// migration' > database/migration.rs
for i in {1..200}; do
    echo 'export {};' > "$large_dir/page-$i.tsx"
done
git add database resources
git commit -qm large-change
large=$(git rev-parse HEAD)

assert_selection rust "$vendored_wrapper" "$large" '' true true
assert_selection frontend "$vendored_wrapper" "$large" '' true false

mkdir -p resources/js/components/assistant
echo '{}' > resources/js/components/assistant/contract.json
git add resources/js/components/assistant/contract.json
git commit -qm contract
contract=$(git rev-parse HEAD)

# The recorded replies are compared with the server, so they select the full suite...
assert_selection rust "$large" "$contract" '' true true
assert_selection frontend "$large" "$contract" '' true false

mkdir -p deploy/share/books
echo 'a guide' > deploy/README.md
git add deploy/README.md
git commit -qm deploy-guide
deploy_guide=$(git rev-parse HEAD)

assert_selection rust "$contract" "$deploy_guide" '' false false

echo 'SELECT 1;' > deploy/share/books/totals.sql
git add deploy/share/books/totals.sql
git commit -qm backup-totals
totals=$(git rev-parse HEAD)

# The backup test runs these scripts, so they select the full suite...
assert_selection rust "$deploy_guide" "$totals" '' true true
assert_selection frontend "$deploy_guide" "$totals" '' false false

echo 'BACKUP_BUCKET=' > deploy/server.conf.example
git add deploy/server.conf.example
git commit -qm server-settings
settings=$(git rev-parse HEAD)

assert_selection rust "$totals" "$settings" '' true true

mkdir -p exam/evening
echo '{}' > exam/evening/sentences.json
git add exam/evening/sentences.json
git commit -qm exam
exam=$(git rev-parse HEAD)

# The exam of the words reads these sentences, so they select the full suite...
assert_selection rust "$settings" "$exam" '' true true
assert_selection frontend "$settings" "$exam" '' false false

mkdir -p scripts/ci
echo 'version=18' > scripts/ci/install-postgres-client.sh
git add scripts/ci/install-postgres-client.sh
git commit -qm postgres-client
client=$(git rev-parse HEAD)

# These are the PostgreSQL commands of the backup test...
assert_selection rust "$settings" "$client" '' true true

echo 'select-checks scenarios passed'
