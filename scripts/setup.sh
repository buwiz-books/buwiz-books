#!/usr/bin/env bash
# Idempotent local setup for Books on Ubuntu: PostgreSQL 18, Poppler, Node deps,
# .env, app key, migrations and demo data. Safe to re-run.
#   scripts/setup.sh          set everything up
#   scripts/setup.sh --start  also start the dev stack and Reverb
set -euo pipefail
cd "$(dirname "$0")/.."

umask 077
db_user=$(id -un)
socket_dir=/var/run/postgresql
DB_URL="postgres://${db_user}@${socket_dir//\//%2F}:55432/books"
if [[ -n ${DATABASE_URL:-}${ADMIN_DATABASE_URL:-}${APP_ENV:-} ]]; then
    echo 'Existing environment detected. Use the manual setup in README.md.' >&2
    exit 1
fi
dotenv_has_utf8_bom() {
    [[ $(head -c 3 .env 2>/dev/null | od -An -tx1 | tr -d ' \n') == efbbbf ]]
}

dotenv_assignment_state() {
    awk -v wanted="$1" '
        function ltrim(value) {
            sub(/^[[:space:]]+/, "", value)
            return value
        }
        function key_length(value, i, ch) {
            for (i = 1; i <= length(value); i++) {
                ch = substr(value, i, 1)
                if (ch !~ /[A-Za-z0-9_.]/) return i - 1
            }
            return length(value)
        }
        function parse_assignment(line, key, rest, key_len) {
            line = ltrim(line)
            parsed_key = ""
            parsed_value = ""
            if (line == "" || substr(line, 1, 1) == "#" || substr(line, 1, 1) !~ /[A-Za-z_]/) return 0
            key_len = key_length(line)
            key = substr(line, 1, key_len)
            rest = ltrim(substr(line, key_len + 1))
            if (key == "export" && substr(rest, 1, 1) != "=") {
                if (substr(rest, 1, 1) !~ /[A-Za-z_]/) return 0
                key_len = key_length(rest)
                key = substr(rest, 1, key_len)
                rest = ltrim(substr(rest, key_len + 1))
            }
            if (substr(rest, 1, 1) != "=") return 0
            parsed_key = key
            parsed_value = substr(rest, 2)
            return 1
        }
        parse_assignment($0) && parsed_key == wanted {
            count++
            if (count == 1) first = parsed_value
        }
        END { printf "%d\t%s", count + 0, first }
    ' .env
}

require_script_env_value() {
    local key=$1 expected=$2 state count value
    state=$(dotenv_assignment_state "$key")
    count=${state%%$'\t'*}
    value=${state#*$'\t'}
    [[ $count == 1 && $value == "$expected" ]]
}

first_dotenv_value() {
    local state
    state=$(dotenv_assignment_state "$1")
    printf '%s' "${state#*$'\t'}"
}

dotenv_assignment_count() {
    local state
    state=$(dotenv_assignment_state "$1")
    printf '%s' "${state%%$'\t'*}"
}

if [[ -e .env ]]; then
    if dotenv_has_utf8_bom; then
        echo 'Custom environment: use manual setup.' >&2
        exit 1
    fi
    for setting in APP_ENV=local DATABASE_URL="$DB_URL" ADMIN_DATABASE_URL="$DB_URL"; do
        key=${setting%%=*}
        require_script_env_value "$key" "${setting#*=}" || { echo 'Custom environment: use manual setup.' >&2; exit 1; }
    done
fi

step() { printf '\n==> %s\n' "$*"; }

step "PostgreSQL 18"
if ! command -v /usr/lib/postgresql/18/bin/postgres >/dev/null 2>&1; then
    sudo install -d -m 0755 /usr/share/postgresql-common/pgdg
    curl -fsSL https://www.postgresql.org/media/keys/ACCC4CF8.asc |
        sudo install -m 0644 /dev/stdin /usr/share/postgresql-common/pgdg/apt.postgresql.org.asc
    echo "deb [signed-by=/usr/share/postgresql-common/pgdg/apt.postgresql.org.asc] https://apt.postgresql.org/pub/repos/apt $(lsb_release -cs)-pgdg main" |
        sudo install -m 0644 /dev/stdin /etc/apt/sources.list.d/pgdg.list
    sudo apt-get update -qq
    sudo DEBIAN_FRONTEND=noninteractive apt-get install -y -qq postgresql-18 postgresql-client-18
fi
pg_hba_is_script_managed() {
    local hba_file=$1
    sudo awk '
        /^[[:space:]]*#/ || /^[[:space:]]*$/ { next }
        $1 == "local" && $NF == "peer" {
            if ($2 == "all" && $3 == "all") user_peer = 1
            next
        }
        $1 == "host" && $NF == "reject" {
            if ($2 == "all" && $3 == "all" && $4 == "127.0.0.1/32") host4_reject = 1
            if ($2 == "all" && $3 == "all" && $4 == "::1/128") host6_reject = 1
            next
        }
        { bad = 1 }
        END { exit !(user_peer && host4_reject && host6_reject && !bad) }
    ' "$hba_file"
}

if ! pg_lsclusters -h | grep -Eq '^18 +books '; then
    sudo pg_createcluster 18 books --port 55432 -- --auth-local=peer --auth-host=reject
    sudo pg_conftool 18 books set listen_addresses ''
    sudo pg_ctlcluster 18 books start
else
    if ! pg_lsclusters -h | grep -Eq '^18 +books +55432 '; then
        echo 'Existing 18/books cluster uses another port. Use manual setup.' >&2
        exit 1
    fi
    if ! configured_hba=$(sudo pg_conftool 18 books show hba_file 2>/dev/null); then
        echo 'Existing 18/books cluster authentication configuration cannot be inspected. Use manual setup.' >&2
        exit 1
    fi
    if [[ $configured_hba != "hba_file = '/etc/postgresql/18/books/pg_hba.conf'" ]]; then
        echo 'Existing 18/books cluster uses a custom hba_file. Use manual setup.' >&2
        exit 1
    fi
    if ! pg_hba_is_script_managed /etc/postgresql/18/books/pg_hba.conf; then
        echo 'Existing 18/books cluster authentication is not the script-managed local peer/reject shape. Use manual setup.' >&2
        exit 1
    fi
    if ! configured_listen=$(sudo pg_conftool 18 books show listen_addresses 2>/dev/null); then
        echo 'Existing 18/books cluster listen configuration cannot be inspected. Use manual setup.' >&2
        exit 1
    fi
    if [[ $configured_listen != "listen_addresses = ''" ]]; then
        echo 'Existing 18/books cluster listens on unexpected addresses. Use manual setup.' >&2
        exit 1
    fi
    sudo pg_ctlcluster 18 books status >/dev/null || sudo pg_ctlcluster 18 books start
    if ! listen_addresses=$(sudo -u postgres psql -X -h "$socket_dir" -p 55432 -d postgres -tAc "SELECT setting FROM pg_settings WHERE name = 'listen_addresses'" 2>/dev/null); then
        echo 'Existing 18/books cluster cannot be inspected through local postgres peer authentication. Use manual setup.' >&2
        exit 1
    fi
    if [[ -n $listen_addresses ]]; then
        echo 'Existing 18/books cluster listens on unexpected addresses. Use manual setup.' >&2
        exit 1
    fi
    if ! active_hba=$(sudo -u postgres psql -X -h "$socket_dir" -p 55432 -d postgres -tAc "SELECT setting FROM pg_settings WHERE name = 'hba_file'" 2>/dev/null); then
        echo 'Existing 18/books cluster authentication file cannot be inspected through local postgres peer authentication. Use manual setup.' >&2
        exit 1
    fi
    if [[ $active_hba != /etc/postgresql/18/books/pg_hba.conf ]] || ! pg_hba_is_script_managed "$active_hba"; then
        echo 'Existing 18/books cluster active authentication file is not script-managed. Use manual setup.' >&2
        exit 1
    fi
fi
db_user_sql=$(printf '%s' "$db_user" | sed "s/'/''/g")
if ! role_state=$(sudo -u postgres psql -X -h "$socket_dir" -p 55432 -d postgres -tAc "SELECT rolcanlogin AND rolsuper FROM pg_roles WHERE rolname = '$db_user_sql'" 2>/dev/null); then
    echo 'Existing 18/books cluster cannot inspect local roles through postgres peer authentication. Use manual setup.' >&2
    exit 1
fi
if [[ -z $role_state ]]; then
    # Local migrations and test databases require admin rights, restricted to this OS user.
    sudo -u postgres createuser -h "$socket_dir" -p 55432 --superuser -- "$db_user"
elif [[ $role_state != t ]]; then
    echo "Existing PostgreSQL role '$db_user' lacks the script-managed login superuser shape. Use manual setup." >&2
    exit 1
fi
pg_args=(-h "$socket_dir" -p 55432 -U "$db_user")
exists=$(psql -X "${pg_args[@]}" -d postgres -tAc "SELECT 1 FROM pg_database WHERE datname = 'books'")
[[ $exists == 1 ]] || createdb "${pg_args[@]}" books

step "Poppler (PDF statement extraction)"
poppler_supported() {
    local tool help version expected='' flag
    local -A flags=([pdfinfo]='-f -l' [pdftotext]='-tsv' [pdftoppm]='-cropbox -scale-to')
    for tool in pdfinfo pdftotext pdftoppm; do
        help=$("$tool" -h 2>&1) || return 1
        [[ $help =~ version[[:space:]]+([0-9]+\.[0-9]+\.[0-9]+) ]] || return 1
        version=${BASH_REMATCH[1]}
        dpkg --compare-versions "$version" ge 22.05.0 || return 1
        [[ $version == "${expected:-$version}" ]] || return 1
        expected=$version
        for flag in ${flags[$tool]}; do
            grep -Eq "^[[:space:]]*${flag}([[:space:]]|$)" <<<"$help" || return 1
        done
    done
}
if ! poppler_supported; then
    scripts/ci/install-poppler.sh
    hash -r
    poppler_supported || { echo 'Check PATH for conflicting Poppler tools.' >&2; exit 1; }
fi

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
grep -q '^APP_KEY=..*' .env || cargo run -q -- key:generate

step "Migrations and demo data"
cargo run -q -- migrate
demo_count=$(psql -X "${pg_args[@]}" -d books -tAc "SELECT count(*) FROM users WHERE email = 'demo@books.local'")
if [[ $demo_count == 0 ]]; then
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
