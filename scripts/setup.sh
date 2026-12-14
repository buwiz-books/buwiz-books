#!/usr/bin/env bash
# Idempotent local setup for Books on Ubuntu: PostgreSQL 18, Poppler, Node deps,
# .env, app key, migrations and demo data. Safe to re-run.
#   scripts/setup.sh          set everything up
#   scripts/setup.sh --start  also start the dev stack and Reverb
set -euo pipefail
cd "$(dirname "$0")/.."

DB_PASSWORD=${DB_PASSWORD:-password}
DB_NAME=${DB_NAME:-laravel}
DEMO_PASSWORD=${DEMO_SEED_PASSWORD:-password}
DB_URL="postgres://postgres:${DB_PASSWORD}@127.0.0.1/${DB_NAME}"

step() { printf '\n==> %s\n' "$*"; }

set_env() {
    local key=$1 value=$2
    if grep -q "^${key}=" .env; then
        [ -n "${3:-}" ] && grep -q "^${key}=..*" .env && return
        sed -i "s#^${key}=.*#${key}=${value}#" .env
    else
        echo "${key}=${value}" >> .env
    fi
}

step "PostgreSQL 18"
if ! command -v /usr/lib/postgresql/18/bin/postgres >/dev/null 2>&1; then
    sudo install -d /usr/share/postgresql-common/pgdg
    sudo curl -fsSo /usr/share/postgresql-common/pgdg/apt.postgresql.org.asc https://www.postgresql.org/media/keys/ACCC4CF8.asc
    echo "deb [signed-by=/usr/share/postgresql-common/pgdg/apt.postgresql.org.asc] https://apt.postgresql.org/pub/repos/apt $(lsb_release -cs)-pgdg main" |
        sudo tee /etc/apt/sources.list.d/pgdg.list >/dev/null
    sudo apt-get update -qq
    sudo DEBIAN_FRONTEND=noninteractive apt-get install -y -qq postgresql-18 postgresql-client-18
fi
sudo service postgresql start >/dev/null
sudo -u postgres psql -qc "ALTER USER postgres PASSWORD '${DB_PASSWORD}';"
sudo -u postgres psql -tAc "SELECT 1 FROM pg_database WHERE datname = '${DB_NAME}'" | grep -q 1 ||
    sudo -u postgres createdb "${DB_NAME}"

step "Poppler (PDF statement extraction)"
command -v pdftotext >/dev/null 2>&1 || scripts/ci/install-poppler.sh

step "Rust toolchain and Node dependencies"
rustup show active-toolchain >/dev/null
npm ci --no-audit --no-fund

step ".env"
[ -f .env ] || cp .env.example .env
set_env DATABASE_URL "$DB_URL"
set_env ADMIN_DATABASE_URL "$DB_URL"
set_env REVERB_APP_ID books-local keep
set_env REVERB_APP_KEY books-local-key keep
set_env REVERB_APP_SECRET books-local-secret keep
set_env DEMO_SEED_PASSWORD "$DEMO_PASSWORD" keep
grep -q '^APP_KEY=..*' .env || cargo run -q -- key:generate

step "Migrations and demo data"
cargo run -q -- migrate
if [ "$(sudo -u postgres psql -d "${DB_NAME}" -tAc "SELECT count(*) FROM users WHERE email = 'demo@books.local'")" = 0 ]; then
    DEMO_SEED_PASSWORD="$DEMO_PASSWORD" cargo run -q -- db:seed
fi

step "Ready"
echo "Sign in at http://localhost:8000 as demo@books.local / ${DEMO_PASSWORD}"
echo "Start with: npm run dev   (and cargo run -- reverb:start for live updates)"

if [ "${1:-}" = "--start" ]; then
    trap 'kill 0' EXIT
    cargo run -q -- reverb:start &
    npm run dev
fi
