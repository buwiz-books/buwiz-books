#!/usr/bin/env bash
# Puts a backup back on the live copy: restore.sh FOLDER, with its database.dump, files.tar.gz and live.env.
# It keeps the replaced database as books_live_before_restore and the replaced files next to the new ones.
set -euo pipefail
backup=$(cd "${1:?usage: restore.sh FOLDER}" && pwd)
[[ $EUID == 0 ]] || { echo "Run this as root." >&2; exit 1; }
[[ -L /srv/books/live/current ]] || { echo "Wait until the live copy is installed." >&2; exit 1; }
for file in database.dump files.tar.gz live.env; do
    [[ -f $backup/$file ]] || { echo "$backup/$file is missing." >&2; exit 1; }
done
sql() { runuser -u postgres -- psql -v ON_ERROR_STOP=1 -q "$@"; }

units=(books-web@live books-reverb@live books-worker-webhooks@live books-worker-default@live books-worker-ai@live)
systemctl stop books-release@live.timer books-schedule@live.timer books-backup.timer
systemctl stop "${units[@]}"

sql -c 'DROP DATABASE IF EXISTS books_live_restored' -c 'CREATE DATABASE books_live_restored'
runuser -u postgres -- pg_restore --exit-on-error --dbname books_live_restored < "$backup/database.dump"
sql << 'SQL'
DROP DATABASE IF EXISTS books_live_before_restore;
ALTER DATABASE books_live RENAME TO books_live_before_restore;
ALTER DATABASE books_live_restored RENAME TO books_live;
REVOKE CONNECT ON DATABASE books_live FROM PUBLIC;
GRANT CONNECT ON DATABASE books_live TO books_live_app, books_live_admin;
SQL

mv /var/lib/books/live/app "/var/lib/books/live/app-before-$(date -u +%Y%m%d%H%M%S)"
tar -xzf "$backup/files.tar.gz" -C /var/lib/books/live
chown -R books-live:books-live /var/lib/books/live/app

# Only this key opens the encrypted columns. The database passwords stay those of this server.
key=$(grep '^APP_KEY=' "$backup/live.env")
sed -i "s|^APP_KEY=.*|$key|" /etc/books/live.env

systemctl start "${units[@]}"
systemctl start books-release@live.timer books-schedule@live.timer books-backup.timer
echo "Restored $backup"
