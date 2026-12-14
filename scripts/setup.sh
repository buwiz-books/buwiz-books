#!/usr/bin/env bash
# Idempotent local setup for Books on Ubuntu: PostgreSQL 18, Poppler, Node deps,
# .env, app key, migrations and demo data. Safe to re-run.
#   scripts/setup.sh          set everything up
#   scripts/setup.sh --start  also start the dev stack and Reverb
set -euo pipefail
cd "$(dirname "$0")/.."

umask 077
DB_URL=postgres://postgres:password@127.0.0.1:55432/books
if [[ -n ${DATABASE_URL:-}${ADMIN_DATABASE_URL:-}${APP_ENV:-} ]]; then
    echo 'Existing environment detected. Use the manual setup in README.md.' >&2
    exit 1
fi

step() { printf '\n==> %s\n' "$*"; }

step "PostgreSQL 18"
if ! command -v /usr/lib/postgresql/18/bin/postgres >/dev/null 2>&1; then
    sudo install -d /usr/share/postgresql-common/pgdg
    sudo curl -fsSo /usr/share/postgresql-common/pgdg/apt.postgresql.org.asc https://www.postgresql.org/media/keys/ACCC4CF8.asc
    echo "deb [signed-by=/usr/share/postgresql-common/pgdg/apt.postgresql.org.asc] https://apt.postgresql.org/pub/repos/apt $(lsb_release -cs)-pgdg main" |
        sudo tee /etc/apt/sources.list.d/pgdg.list >/dev/null
    sudo apt-get update -qq
    sudo DEBIAN_FRONTEND=noninteractive apt-get install -y -qq postgresql-18 postgresql-client-18
fi
if ! pg_lsclusters -h | grep -Eq '^18 +books '; then
    sudo pg_createcluster 18 books --port 55432 --start
    sudo -u postgres psql -p 55432 -v ON_ERROR_STOP=1 -c "ALTER USER postgres PASSWORD 'password'"
else
    sudo pg_ctlcluster 18 books status >/dev/null || sudo pg_ctlcluster 18 books start
fi
sudo -u postgres psql -p 55432 -tAc "SELECT 1 FROM pg_database WHERE datname = 'books'" | grep -qx 1 ||
    sudo -u postgres createdb -p 55432 books

step "Poppler (PDF statement extraction)"
command -v pdftotext >/dev/null 2>&1 || scripts/ci/install-poppler.sh

step "Rust toolchain and Node dependencies"
if ! printf '%s\n' 1.99.0 "$(rustc --version | cut -d" " -f2)" | sort -VC; then
    rustup toolchain install 1.99.0
    rustup override set 1.99.0
fi
npm ci --no-audit --no-fund

step ".env"
if [[ ! -e .env ]]; then
    sed -e "s|^\(ADMIN_\)\?DATABASE_URL=.*|\1DATABASE_URL=$DB_URL|" \
        -e 's/^REVERB_APP_ID=$/REVERB_APP_ID=books-local/' \
        -e 's/^REVERB_APP_KEY=$/REVERB_APP_KEY=books-local-key/' \
        -e "s/^REVERB_APP_SECRET=$/REVERB_APP_SECRET=$(openssl rand -hex 32)/" .env.example > .env
fi
for setting in APP_ENV=local DATABASE_URL=$DB_URL ADMIN_DATABASE_URL=$DB_URL; do
    grep -Fxq "$setting" .env || { echo 'Custom environment: use manual setup.' >&2; exit 1; }
done
grep -q '^APP_KEY=..*' .env || cargo run -q -- key:generate

step "Migrations and demo data"
cargo run -q -- migrate
if [ "$(sudo -u postgres psql -p 55432 -d books -tAc "SELECT count(*) FROM users WHERE email = 'demo@books.local'")" = 0 ]; then
    DEMO_SEED_PASSWORD="${DEMO_SEED_PASSWORD:-password}" cargo run -q -- db:seed
fi

step "Ready"
echo "Sign in at http://localhost:8000 as demo@books.local"
echo "Start with: npm run dev   (and cargo run -- reverb:start for live updates)"

if [ "${1:-}" = "--start" ]; then
    cargo run -q -- reverb:start &
    reverb=$!
    trap 'kill "$reverb" 2>/dev/null || true' EXIT
    npm run dev
fi
