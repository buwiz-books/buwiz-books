#!/usr/bin/env bash
# Puts a backup back on the live copy: restore.sh FOLDER, with its database.dump, files.tar.gz and live.env.
# It keeps the replaced database and files under a name with the time of the restore.
set -euo pipefail
backup=$(cd "${1:?usage: restore.sh FOLDER}" && pwd)
[[ $EUID == 0 ]] || { echo "Run this as root." >&2; exit 1; }
[[ -L /srv/books/live/current ]] || { echo "Wait until the live copy is installed." >&2; exit 1; }
for file in database.dump files.tar.gz live.env; do
    [[ -f $backup/$file ]] || { echo "$backup/$file is missing." >&2; exit 1; }
done
grep -Eq "^APP_KEY=[\"']?[^\"'[:space:]]" "$backup/live.env" || {
    echo "$backup/live.env has no APP_KEY, so nobody could read the encrypted columns of this backup." >&2
    exit 1
}
# The scripts read these lines with the shell once they are in the settings of the server.
key='[A-Za-z0-9+/=:,_-]*'
[[ -z $(grep -E '^APP_(KEY|PREVIOUS_KEYS)=' "$backup/live.env" | grep -Ev "^[A-Z_]+=($key|\"$key\"|'$key')$" || true) ]] || {
    echo "$backup/live.env holds something else than keys in APP_KEY or APP_PREVIOUS_KEYS." >&2
    exit 1
}
sql() { runuser -u postgres -- psql -v ON_ERROR_STOP=1 -q "$@"; }
now=$(date -u +%Y%m%d%H%M%S)
files=/var/lib/books/live

exec 9> /run/books-release-live.lock
flock -n 9 || { echo "A release, a backup, a restore, a check or a setup is running. Try again when it is done." >&2; exit 1; }
systemctl stop books-release@live.timer books-backup.timer
trap 'systemctl start books-release@live.timer books-backup.timer' EXIT

# The live copy keeps running until the backup is loaded and has the tables that the current version needs.
sql -c 'DROP DATABASE IF EXISTS books_live_restored' -c 'CREATE DATABASE books_live_restored' \
    -c 'REVOKE CONNECT ON DATABASE books_live_restored FROM PUBLIC' \
    -c 'GRANT CONNECT ON DATABASE books_live_restored TO books_live_app, books_live_admin'
runuser -u postgres -- pg_restore --exit-on-error --dbname books_live_restored < "$backup/database.dump"
(
    set -a
    # shellcheck source=/dev/null
    source /etc/books/live.env
    DATABASE_URL="postgres:///books_live_restored?host=/var/run/postgresql&user=postgres"
    # shellcheck disable=SC2034 # set -a exports it to the migration
    ADMIN_DATABASE_URL=$DATABASE_URL
    cd /srv/books/live/current
    runuser -u postgres -- ./books migrate --force
)
rm -rf "$files/restoring"
install -d "$files/restoring"
tar -xzf "$backup/files.tar.gz" -C "$files/restoring"
chown -R books-live:books-live "$files/restoring"

units=(books-web@live books-reverb@live books-worker-webhooks@live books-worker-default@live books-worker-ai@live)
trap 'systemctl start "${units[@]}" books-schedule@live.timer books-release@live.timer books-backup.timer' EXIT
echo "Waiting for the jobs that run now. The site stays open until they are done."
systemctl stop books-schedule@live.timer books-schedule@live.service "${units[@]:2}"
systemctl stop "${units[@]:0:2}"

sql -c "SELECT pg_terminate_backend(pid) FROM pg_stat_activity WHERE datname = 'books_live'" > /dev/null
sql --single-transaction -c "ALTER DATABASE books_live RENAME TO books_live_before_$now" \
    -c 'ALTER DATABASE books_live_restored RENAME TO books_live'
mv "$files/app" "$files/app-before-$now"
mv "$files/restoring/app" "$files/app"
rmdir "$files/restoring"

# Only these keys open the encrypted columns. The database passwords stay those of this server.
cp -p /etc/books/live.env "/etc/books/live.env-before-$now"
sed -i '/^APP_KEY=/d; /^APP_PREVIOUS_KEYS=/d' /etc/books/live.env
grep -E '^APP_(KEY|PREVIOUS_KEYS)=' "$backup/live.env" >> /etc/books/live.env

echo "Restored $backup. The replaced data is in the database books_live_before_$now, in $files/app-before-$now"
echo "and, with the keys that open it, in /etc/books/live.env-before-$now."
