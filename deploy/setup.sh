#!/usr/bin/env bash
# Sets up a fresh Ubuntu 24.04 server. Safe to run again: it keeps the databases, files and secrets it finds.
set -euo pipefail
umask 022

here=$(cd "$(dirname "$0")" && pwd)
config=/etc/books/server.conf
[[ $EUID == 0 ]] || { echo "Run this as root." >&2; exit 1; }
[[ -f $config ]] || { echo "Copy server.conf.example to $config and fill it in first." >&2; exit 1; }
# shellcheck source=deploy/server.conf.example
source "$config"
: "${LIVE_DOMAIN:?}" "${TEST_DOMAIN:?}" "${FOUNDERS:?}" "${MAIL_FROM:?}" "${MAIL_REGION:?}" "${BACKUP_BUCKET:?}" "${RELEASES_URL:?}"

# PostgreSQL, the scripts and the units never change under a release, a backup, a restore or a check that still runs.
exec 8> /run/books-release-test.lock 9> /run/books-release-live.lock
for lock in 8 9; do
    flock -n "$lock" || {
        echo "Waiting until the release, backup, restore, check or setup that runs now is done."
        flock "$lock"
    }
done

export DEBIAN_FRONTEND=noninteractive
install -d /usr/share/postgresql-common/pgdg
curl -fsSL https://www.postgresql.org/media/keys/ACCC4CF8.asc -o /usr/share/postgresql-common/pgdg/apt.postgresql.org.asc
echo "deb [signed-by=/usr/share/postgresql-common/pgdg/apt.postgresql.org.asc] https://apt.postgresql.org/pub/repos/apt noble-pgdg main" \
    > /etc/apt/sources.list.d/pgdg.list
curl -fsSL https://dl.cloudsmith.io/public/caddy/stable/gpg.key | gpg --dearmor --yes -o /usr/share/keyrings/caddy-stable-archive-keyring.gpg
echo "deb [signed-by=/usr/share/keyrings/caddy-stable-archive-keyring.gpg] https://dl.cloudsmith.io/public/caddy/stable/deb/debian any-version main" \
    > /etc/apt/sources.list.d/caddy-stable.list
chmod a+r /usr/share/keyrings/caddy-stable-archive-keyring.gpg
apt-get update -qq
apt-get install -y -qq postgresql-18 poppler-utils caddy unattended-upgrades openssl
# Ubuntu only updates its own packages by itself.
cat > /etc/apt/apt.conf.d/52books << 'APT'
Unattended-Upgrade::Origins-Pattern { "site=apt.postgresql.org"; "site=dl.cloudsmith.io"; };
APT
command -v aws > /dev/null || snap install aws-cli --classic

if [[ ! -f /swapfile && -z $(swapon --show) ]]; then
    fallocate -l 2G /swapfile
    chmod 600 /swapfile
    mkswap /swapfile
    swapon /swapfile
    echo '/swapfile none swap sw 0 0' >> /etc/fstab
fi

# Both copies keep a pool of connections in each of their five processes.
echo "max_connections = 300" > /etc/postgresql/18/main/conf.d/books.conf
systemctl restart postgresql@18-main

install -m 0755 "$here"/bin/* /usr/local/bin/
install -D -m 0644 "$here/share/books/totals.sql" /usr/local/share/books/totals.sql
install -m 0644 "$here"/systemd/* /etc/systemd/system/

create_copy() {
    local copy=$1 domain=$2 name=$3 web_port=$4 reverb_port=$5
    local user=books-$copy env=/etc/books/$copy.env app_password admin_password

    id "$user" &> /dev/null || useradd --system --shell /usr/sbin/nologin --home-dir "/var/lib/books/$copy" "$user"
    install -d -o "$user" -g "$user" -m 0750 "/var/lib/books/$copy" "/var/lib/books/$copy/app" "/var/lib/books/$copy/logs"
    install -d "/srv/books/$copy/releases" "/srv/books/$copy/passed" "/srv/books/$copy/failed"

    if [[ ! -f $env ]]; then
        app_password=$(openssl rand -hex 24)
        admin_password=$(openssl rand -hex 24)
        runuser -u postgres -- psql -v ON_ERROR_STOP=1 -q << SQL
SELECT 'CREATE DATABASE books_$copy' WHERE NOT EXISTS (SELECT FROM pg_database WHERE datname = 'books_$copy') \gexec
SELECT 'CREATE ROLE books_${copy}_app' WHERE NOT EXISTS (SELECT FROM pg_roles WHERE rolname = 'books_${copy}_app') \gexec
SELECT 'CREATE ROLE books_${copy}_admin' WHERE NOT EXISTS (SELECT FROM pg_roles WHERE rolname = 'books_${copy}_admin') \gexec
ALTER ROLE books_${copy}_app LOGIN PASSWORD '$app_password' NOSUPERUSER NOCREATEDB NOCREATEROLE NOBYPASSRLS;
ALTER ROLE books_${copy}_admin LOGIN PASSWORD '$admin_password' NOSUPERUSER NOCREATEDB NOCREATEROLE BYPASSRLS;
REVOKE CONNECT ON DATABASE books_$copy FROM PUBLIC;
GRANT CONNECT ON DATABASE books_$copy TO books_${copy}_app, books_${copy}_admin;
SQL
        (
            umask 077
            cat > "$env.new" << ENV
APP_NAME="$name"
APP_ENV=production
APP_DEBUG=false
APP_KEY=base64:$(openssl rand -base64 32)
APP_URL=https://$domain
LOG_CHANNEL=stderr
LOG_LEVEL=info
SERVER_HOST=127.0.0.1
SERVER_PORT=$web_port
SERVER_IDLE_TIMEOUT=150
DB_CONNECTION=postgres
DATABASE_URL=postgres://books_${copy}_app:$app_password@127.0.0.1:5432/books_$copy
ADMIN_DATABASE_URL=postgres://books_${copy}_admin:$admin_password@127.0.0.1:5432/books_$copy
SESSION_DRIVER=database
CACHE_STORE=database
QUEUE_CONNECTION=database
FILESYSTEM_DISK=local
BROADCAST_CONNECTION=reverb
REVERB_APP_ID=books
REVERB_APP_KEY=books
REVERB_APP_SECRET=$(openssl rand -hex 32)
REVERB_APP_ALLOWED_ORIGINS=$domain
REVERB_HOST=127.0.0.1
REVERB_PORT=$reverb_port
REVERB_SCHEME=http
REVERB_SERVER_HOST=127.0.0.1
REVERB_SERVER_PORT=$reverb_port
MAIL_MAILER=ses
MAIL_FROM_ADDRESS=$MAIL_FROM
MAIL_FROM_NAME="$name"
AWS_DEFAULT_REGION=$MAIL_REGION
BOOKS_SIGN_UP=invited
BOOKS_FOUNDERS=$FOUNDERS
ENV
        )
        mv "$env.new" "$env"
    fi

    cat << CADDY
$domain {
    encode zstd gzip
    # Only the browsers' socket is public. The app publishes to Reverb directly.
    @socket path /app/*
    reverse_proxy @socket 127.0.0.1:$reverb_port
    reverse_proxy 127.0.0.1:$web_port
}
CADDY
}

{
    create_copy test "$TEST_DOMAIN" "Books (test copy)" 8001 8081
    create_copy live "$LIVE_DOMAIN" "Books" 8000 8080
} > /etc/caddy/Caddyfile.new
caddy validate --config /etc/caddy/Caddyfile.new --adapter caddyfile > /dev/null
mv /etc/caddy/Caddyfile.new /etc/caddy/Caddyfile
systemctl enable --now caddy
systemctl reload caddy

systemctl daemon-reload
systemctl enable --now books-release@test.timer books-release@live.timer books-backup.timer
echo "Ready. The server now fetches each new version by itself."
