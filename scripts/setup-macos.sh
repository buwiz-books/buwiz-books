#!/usr/bin/env bash
# Idempotent local setup for Books on macOS: PostgreSQL 18, Poppler, Node deps,
# .env, app key, migrations and demo data. Safe to re-run.
#   scripts/setup-macos.sh          set everything up
#   scripts/setup-macos.sh --start  also start the dev stack and Reverb
set -euo pipefail
cd "$(dirname "$0")/.."

umask 077
pg_port=55432
socket_dir=/tmp
socket_url=%2Ftmp
db_user=postgres
app_support="$HOME/Library/Application Support/Books"
data_dir="$app_support/postgresql-18"
password_file="$data_dir/.books-db-password"
password_stage="$app_support/.books-db-password.new"
log_file="$app_support/postgresql-18.log"

fail() {
    echo "$1" >&2
    exit 1
}

step() { printf '\n==> %s\n' "$*"; }

version_ge() {
    [ "$(printf '%s\n%s\n' "$2" "$1" | sort -t. -k1,1n -k2,2n -k3,3n | head -1)" = "$2" ]
}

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

if [[ -n ${DATABASE_URL:-}${ADMIN_DATABASE_URL:-}${APP_ENV:-} ]]; then
    fail 'Existing environment detected. Use the manual setup in README.md.'
fi

url_shape="^postgres://${db_user}:[0-9a-f]{64}@${socket_url}:${pg_port}/books$"
existing_password=''
if [[ -e .env ]]; then
    if dotenv_has_utf8_bom; then
        fail 'Custom environment: use manual setup.'
    fi
    for key in APP_ENV DATABASE_URL ADMIN_DATABASE_URL; do
        [[ $(dotenv_assignment_count "$key") == 1 ]] || fail 'Custom environment: use manual setup.'
    done
    [[ $(first_dotenv_value APP_ENV) == local ]] || fail 'Custom environment: use manual setup.'
    database_url=$(first_dotenv_value DATABASE_URL)
    admin_database_url=$(first_dotenv_value ADMIN_DATABASE_URL)
    [[ $database_url =~ $url_shape ]] || fail 'Custom environment: use manual setup.'
    [[ $admin_database_url =~ $url_shape ]] || fail 'Custom environment: use manual setup.'
    [[ $database_url == "$admin_database_url" ]] ||
        fail 'Custom environment: use manual setup.'
    existing_password=${database_url#postgres://postgres:}
    existing_password=${existing_password%%@*}
fi
DB_URL=''

step "PostgreSQL 18"
command -v brew >/dev/null 2>&1 ||
    fail 'Homebrew is required. Install it from https://brew.sh/, then rerun scripts/setup-macos.sh.'
if ! brew list --versions postgresql@18 >/dev/null 2>&1; then
    brew install postgresql@18
fi
pg_bin="$(brew --prefix postgresql@18)/bin"
[[ -x $pg_bin/initdb && -x $pg_bin/pg_ctl && -x $pg_bin/psql ]] ||
    fail 'Homebrew postgresql@18 binaries were not found. Use the manual setup in README.md.'

mkdir -p "$app_support"
chmod 700 "$app_support" 2>/dev/null || true
if [[ ! -e $data_dir ]]; then
    password=${existing_password:-$(openssl rand -hex 32)}
    printf '%s\n' "$password" > "$password_stage"
    chmod 600 "$password_stage"
    if ! "$pg_bin/initdb" -D "$data_dir" -U "$db_user" -E UTF8 \
        --auth-local=scram-sha-256 --auth-host=reject --pwfile="$password_stage"; then
        rm -f "$password_stage"
        fail 'PostgreSQL cluster initialization failed.'
    fi
    mv "$password_stage" "$password_file"
    chmod 600 "$password_file"
    cat >> "$data_dir/postgresql.conf" <<EOF_CONF

listen_addresses = ''
port = $pg_port
unix_socket_directories = '$socket_dir'
EOF_CONF
elif [[ -f $data_dir/PG_VERSION ]]; then
    [[ $(cat "$data_dir/PG_VERSION") == 18 ]] ||
        fail "Existing Books PostgreSQL data directory is not version 18. Move it aside or use manual setup."
    if [[ ! -f $password_file && -f $password_stage ]]; then
        mv "$password_stage" "$password_file"
        chmod 600 "$password_file"
    fi
    [[ -f $password_file ]] ||
        fail 'Existing Books PostgreSQL data directory has no script-managed password file. Use manual setup.'
    password=$(cat "$password_file")
    [[ $password =~ ^[0-9a-f]{64}$ ]] ||
        fail 'Existing Books PostgreSQL password file is malformed. Use manual setup.'
else
    fail "Existing path $data_dir is not a PostgreSQL 18 data directory. Move it aside or use manual setup."
fi
DB_URL="postgres://${db_user}:${password}@${socket_url}:${pg_port}/books"
if [[ -e .env ]]; then
    require_script_env_value DATABASE_URL "$DB_URL" || fail 'Custom environment: use manual setup.'
    require_script_env_value ADMIN_DATABASE_URL "$DB_URL" || fail 'Custom environment: use manual setup.'
fi

pg_hba_is_script_managed() {
    awk '
        /^[[:space:]]*#/ || /^[[:space:]]*$/ { next }
        $1 == "local" && $NF == "scram-sha-256" {
            if ($2 == "all" && $3 == "all") local_scram = 1
            next
        }
        $1 == "host" && $NF == "reject" {
            if ($2 == "all" && $3 == "all" && $4 == "127.0.0.1/32") host4_reject = 1
            if ($2 == "all" && $3 == "all" && $4 == "::1/128") host6_reject = 1
            next
        }
        { bad = 1 }
        END { exit !(local_scram && host4_reject && host6_reject && !bad) }
    ' "$data_dir/pg_hba.conf"
}
if ! pg_hba_is_script_managed; then
    fail 'Existing Books PostgreSQL cluster authentication is not the script-managed local SCRAM/reject shape. Use manual setup.'
fi
if ! grep -Fxq "listen_addresses = ''" "$data_dir/postgresql.conf" ||
    ! grep -Fxq "port = $pg_port" "$data_dir/postgresql.conf" ||
    ! grep -Fxq "unix_socket_directories = '$socket_dir'" "$data_dir/postgresql.conf"; then
    fail 'Existing Books PostgreSQL cluster uses unexpected listen, port, or socket settings. Use manual setup.'
fi

if ! "$pg_bin/pg_ctl" -D "$data_dir" status >/dev/null 2>&1; then
    "$pg_bin/pg_ctl" -D "$data_dir" -l "$log_file" start
fi
pg_settings=$(PGPASSWORD="$password" "$pg_bin/psql" -X -h "$socket_dir" -p "$pg_port" -U "$db_user" -d postgres -tAc \
    "SELECT (SELECT setting FROM pg_settings WHERE name = 'listen_addresses') || '|' ||
            (SELECT setting FROM pg_settings WHERE name = 'port') || '|' ||
            (SELECT setting FROM pg_settings WHERE name = 'unix_socket_directories')" 2>/dev/null) ||
    fail 'Existing Books PostgreSQL cluster cannot be inspected with its script-managed local credentials. Use manual setup.'
[[ $pg_settings == "|$pg_port|$socket_dir" ]] ||
    fail 'Existing Books PostgreSQL cluster uses unexpected listen, port, or socket settings. Use manual setup.'

pg_args=(-h "$socket_dir" -p "$pg_port" -U "$db_user")
exists=$(PGPASSWORD="$password" "$pg_bin/psql" -X "${pg_args[@]}" -d postgres -tAc "SELECT 1 FROM pg_database WHERE datname = 'books'")
[[ $exists == 1 ]] || PGPASSWORD="$password" "$pg_bin/createdb" "${pg_args[@]}" books

step "Poppler (PDF statement extraction)"
poppler_supported() {
    local tool help version expected='' flag required
    for tool in pdfinfo pdftotext pdftoppm; do
        help=$("$tool" -h 2>&1) || return 1
        [[ $help =~ version[[:space:]]+([0-9]+\.[0-9]+\.[0-9]+) ]] || return 1
        version=${BASH_REMATCH[1]}
        version_ge "$version" 22.05.0 || return 1
        [[ $version == "${expected:-$version}" ]] || return 1
        expected=$version
        case $tool in
            pdfinfo) required='-f -l' ;;
            pdftotext) required='-tsv' ;;
            pdftoppm) required='-cropbox -scale-to' ;;
        esac
        for flag in $required; do
            grep -Eq "^[[:space:]]*${flag}([[:space:]]|$)" <<<"$help" || return 1
        done
    done
}
if ! poppler_supported; then
    brew install poppler
    hash -r
    poppler_supported || fail 'Check PATH for conflicting Poppler tools.'
fi

step "Rust toolchain and Node dependencies"
if ! command -v rustc >/dev/null 2>&1; then
    fail 'Rust is required. Install it with https://rustup.rs/, then rerun scripts/setup-macos.sh.'
fi
rust_version=$(rustc --version | cut -d' ' -f2)
if ! version_ge "$rust_version" 1.99.0; then
    if command -v rustup >/dev/null 2>&1; then
        rustup toolchain install 1.99.0
        rustup override set 1.99.0
    else
        fail 'Rust 1.99.0 or newer is required. Upgrade Rust, then rerun scripts/setup-macos.sh.'
    fi
fi
if ! command -v node >/dev/null 2>&1 || ! command -v npm >/dev/null 2>&1; then
    fail 'Node.js 24+ (or 22.18+) with npm is required. Install it, then rerun scripts/setup-macos.sh.'
fi
node_version=$(node --version)
node_version=${node_version#v}
node_major=${node_version%%.*}
node_rest=${node_version#*.}
node_minor=${node_rest%%.*}
if ! { [[ $node_major -gt 24 ]] || [[ $node_major -eq 24 ]] || { [[ $node_major -eq 22 ]] && [[ $node_minor -ge 18 ]]; }; }; then
    fail 'Node.js 24+ (or 22.18+) is required. Upgrade Node.js, then rerun scripts/setup-macos.sh.'
fi
npm ci --no-audit --no-fund

step ".env"
if [[ ! -e .env ]]; then
    reverb_secret=$(openssl rand -hex 32)
    sed -E -e "s|^(ADMIN_)?DATABASE_URL=.*|\1DATABASE_URL=$DB_URL|" \
        -e 's/^REVERB_APP_ID=$/REVERB_APP_ID=books-local/' \
        -e 's/^REVERB_APP_KEY=$/REVERB_APP_KEY=books-local-key/' \
        -e "s/^REVERB_APP_SECRET=$/REVERB_APP_SECRET=$reverb_secret/" .env.example > .env
fi
grep -q '^APP_KEY=..*' .env || cargo run -q -- key:generate

step "Migrations and demo data"
cargo run -q -- migrate
demo_count=$(PGPASSWORD="$password" "$pg_bin/psql" -X "${pg_args[@]}" -d books -tAc "SELECT count(*) FROM users WHERE email = 'demo@books.local'")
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
