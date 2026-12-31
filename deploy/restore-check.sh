#!/usr/bin/env bash
# Proves that a backup comes back: restore-check.sh FOLDER, with its database.dump, totals.txt and totals.sql.
# It restores into a new database of its own, compares the totals, and removes that database again.
# Exit code 3 means that another version of totals.sql counted this backup, and 1 that it isn't the same or
# couldn't be checked.
set -euo pipefail
backup=$(cd "${1:?usage: restore-check.sh FOLDER}" && pwd)
for file in database.dump totals.txt; do
    [[ -f $backup/$file ]] || { echo "This backup can't be checked: $backup/$file is missing." >&2; exit 1; }
done
# The totals.sql of the backup is only compared with this one, and never run.
counting=$(dirname "$0")/share/books/totals.sql
if [[ $EUID == 0 ]]; then counting=/usr/local/share/books/totals.sql; fi
[[ -f $counting ]] || { echo "Run setup.sh on this server first: $counting is missing." >&2; exit 1; }
# On the server root works as postgres. Anybody else uses their own PostgreSQL login.
as_postgres() { if [[ $EUID == 0 ]]; then runuser -u postgres -- "$@"; else "$@"; fi; }
sql() { as_postgres psql -X -v ON_ERROR_STOP=1 -q "$@"; }
if [[ $EUID == 0 ]]; then
    # A backup, a release, a restore, a check and a setup never run at the same time on the server.
    exec 9> /run/books-release-live.lock
    flock -n 9 || {
        echo "Waiting until the release, backup, restore, check or setup that runs now is done."
        flock 9
    }
    for left in $(sql -At -d postgres -c "SELECT datname FROM pg_database WHERE datname ~ '^books_check_[0-9_]+$'"); do
        echo "Removing $left, which a check that was stopped left behind."
        sql -d postgres -c "DROP DATABASE IF EXISTS $left WITH (FORCE)"
    done
fi
# A copy holds no roles. The first version that a server installs makes them.
missing=$(sql -At -d postgres -c "SELECT string_agg(name, ', ')
    FROM unnest(ARRAY['app_runtime', 'app_assistant_view_owner', 'app_assistant_readonly']) name
    WHERE name NOT IN (SELECT rolname FROM pg_roles)")
[[ -z $missing ]] || { echo "Install a version of Books on this server first: it lacks the roles $missing." >&2; exit 1; }
if [[ $EUID == 0 ]]; then
    size=$(sed -n 's/^database size|//p' "$backup/totals.txt")
    # Bash would run what other text holds, and can't count further than this.
    if [[ ! $size =~ ^[1-9][0-9]{0,14}$ ]]; then
        echo "This backup doesn't say how large its database is, so the check counts ten times its database.dump."
        size=$(($(wc -c < "$backup/database.dump") * 10))
    fi
    live=$(sql -At -d postgres -c "SELECT pg_database_size('books_live')")
    # In KB, like df. The live database shares this disk.
    needed=$(((size > live ? size : live) * 3 / 2 / 1024))
    # A restore also fills PostgreSQL's journal, up to this size.
    journal=$(($(sql -At -d postgres -c "SELECT pg_size_bytes(current_setting('max_wal_size'))") / 1024))
    data=$(sql -At -d postgres -c 'SHOW data_directory')
    free=$(df -Pk "$data" | awk 'NR == 2 { print $4 }')
    ((free >= needed + journal)) || {
        echo "The check needs $((needed / 1024 + 1)) MB for the database and $((journal / 1024)) MB for PostgreSQL's journal," \
            "and only $((free / 1024)) MB is free in $data." >&2
        exit 1
    }
fi
database=books_check_$(date -u +%Y%m%d%H%M%S)_$$

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
# This fails when the database exists, so the check never touches one that it didn't make.
sql -d postgres -c "CREATE DATABASE $database TEMPLATE template0"
clean_up() {
    rm -rf "$work"
    sql -d postgres -c "DROP DATABASE IF EXISTS $database WITH (FORCE)" ||
        echo "The database $database is left. Remove it by hand." >&2
}
trap clean_up EXIT
sql -d postgres -c "REVOKE CONNECT ON DATABASE $database FROM PUBLIC"

as_postgres pg_restore --exit-on-error --dbname "$database" < "$backup/database.dump"
other_version=false
if [[ ! -f $backup/totals.sql ]]; then
    echo "The folder has no totals.sql, so the check cannot tell whether another version counted this backup."
elif ! cmp -s "$backup/totals.sql" "$counting"; then
    other_version=true
fi
sql -At -d "$database" < "$counting" > "$work/totals.txt" || {
    echo "The totals of the restored copy could not be counted." >&2
    exit 1
}

# The size is only for the free space: a database that comes back is packed tighter.
sed '/^database size|/d' "$backup/totals.txt" > "$work/expected.txt"
same=true
diff "$work/expected.txt" "$work/totals.txt" > "$work/differences" || same=false
if ! $same; then
    echo "Not the same. < is the backup, > is what came back:"
    grep '^[<>]' "$work/differences"
fi
if $other_version; then
    echo "This backup was counted by another version of totals.sql, so differences may come from that."
    exit 3
fi
$same || exit 1
echo "Same"
