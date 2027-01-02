#!/usr/bin/env bash
# Tries the whole server setup on a throwaway Ubuntu 24.04 machine. It replaces PostgreSQL: never run it on a real server.
set -euo pipefail
[[ ${GITHUB_ACTIONS:-} == true && $EUID == 0 ]] || { echo "Only for a GitHub runner, as root." >&2; exit 1; }
here=$(cd "$(dirname "$0")" && pwd)
bundle=${1:?usage: rehearse.sh BOOKS_TAR_GZ}
releases=/srv/rehearsal
bucket=/srv/rehearsal-bucket

step() { echo "== $*"; }
fail() {
    echo "FAILED: $*" >&2
    journalctl -u 'books-*' -n 80 --no-pager >&2
    exit 1
}
trap 'fail "line $LINENO"' ERR
publish() {
    mkdir -p "$releases/$1" "$releases/channels"
    cp "$2" "$releases/$1/books.tar.gz"
}
point() { echo "$2 $(sha256sum "$releases/$2/books.tar.gz" | cut -d' ' -f1)" > "$releases/channels/$1"; }
runs() { [[ $(readlink "/srv/books/$1/current") == "releases/$2" ]] || fail "the $1 copy doesn't run $2"; }
page() { curl -fsSk --retry 10 --retry-all-errors --retry-delay 2 --resolve "$1:443:127.0.0.1" "https://$1/login"; }
broken_build() {
    local dir
    dir=$(mktemp -d)
    tar -xzf "$bundle" -C "$dir"
    mv "$dir/books" "$dir/real"
    printf '#!/bin/sh\n%s\n' "$2" > "$dir/books"
    chmod +x "$dir/books"
    tar -czf "$dir.tar.gz" -C "$dir" .
    publish "$1" "$dir.tar.gz"
}

apt-get purge -y -qq 'postgresql*' > /dev/null
rm -rf /etc/postgresql /var/lib/postgresql

# Stands in for Amazon: keeps what is sent to the bucket and notes the emails.
mkdir -p "$bucket"
rm -f /usr/local/bin/aws
cat > /usr/local/bin/aws << AWS
#!/bin/bash
if [[ \$1 == s3 ]]; then
    while [[ -e "$bucket/hold" ]]; do touch "$bucket/held"; sleep 1; done
    target="$bucket/\${5#s3://}"
    mkdir -p "\$(dirname "\$target")"
    cp "\$4" "\$target"
else
    echo "\$*" >> "$bucket/emails"
fi
AWS
chmod +x /usr/local/bin/aws

mkdir -p /etc/books
cat > /etc/books/server.conf << CONF
LIVE_DOMAIN=books.localhost
TEST_DOMAIN=books-test.localhost
FOUNDERS=owner@example.com,second@example.com
MAIL_FROM=books@example.com
MAIL_REGION=ap-southeast-1
BACKUP_BUCKET=backups
RELEASES_URL=file://$releases
CONF

step "Setting up, twice, keeps the same secrets"
"$here/setup.sh"
before=$(sha256sum /etc/books/*.env)
"$here/setup.sh"
[[ $before == "$(sha256sum /etc/books/*.env)" ]] || fail "the second setup changed the settings"
systemctl stop books-release@test.timer books-release@live.timer

step "The live copy waits for the test copy"
publish build-1 "$bundle"
point test build-1
point live build-1
books-release live
[[ ! -e /srv/books/live/current ]] || fail "the live copy did not wait"

step "Both copies start"
systemctl start books-release@test
runs test build-1
systemctl start books-release@live
runs live build-1
for copy in test live; do
    domain=$(sed -n 's|^APP_URL=https://||p' "/etc/books/$copy.env")
    page "$domain" | grep -q 'build/assets' || fail "the sign-in page of $domain has no assets"
    asset=$(page "$domain" | grep -o '/build/assets/[^"]*\.js' | head -1)
    curl -fsSk --resolve "$domain:443:127.0.0.1" -o /dev/null "https://$domain$asset" || fail "$asset is missing"
    socket=$(curl -sk --http1.1 --max-time 3 --resolve "$domain:443:127.0.0.1" -o /dev/null -w '%{http_code}' \
        -H 'Connection: Upgrade' -H 'Upgrade: websocket' -H 'Sec-WebSocket-Version: 13' \
        -H 'Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==' -H "Origin: https://$domain" \
        "https://$domain/app/books?protocol=7") || true
    [[ $socket == 101 ]] || fail "the socket of $domain answered $socket"
    for unit in web reverb worker-webhooks worker-default worker-ai; do
        systemctl is-active -q "books-$unit@$copy" || fail "books-$unit@$copy is not running"
        systemctl is-enabled -q "books-$unit@$copy" || fail "books-$unit@$copy won't start after a reboot"
    done
    systemctl start "books-schedule@$copy" || fail "the scheduled tasks of $copy fail"
    books "$copy" migrate:status > /dev/null || fail "books $copy can't run a command"
done

step "The test copy can't open the live database"
test_login=$(sed -n 's|^ADMIN_DATABASE_URL=||p' /etc/books/test.env)
psql "$test_login" -qc 'SELECT 1' > /dev/null || fail "the test login doesn't work"
! psql "${test_login%/*}/books_live" -qc 'SELECT 1' 2> /dev/null || fail "the test login opens the live database"

step "A version that can't migrate, or can't start, leaves the old one running"
broken_build build-2 'exit 1'
# shellcheck disable=SC2016
broken_build build-3 'if [ "$1" = migrate ]; then exec ./real "$@"; fi; exit 1'
for build in build-2 build-3; do
    point test "$build"
    ! systemctl start books-release@test 2> /dev/null || fail "$build was accepted"
    runs test build-1
    page books-test.localhost > /dev/null || fail "the test copy stopped after $build"
    books-release test || fail "$build was tried again"
done
sleep 3
[[ $(grep -c 'owner@example.com second@example.com' "$bucket/emails") == 2 ]] || fail "the founders got no alert"

step "The next good version installs, after a backup"
publish build-4 "$bundle"
point test build-4
point live build-4
echo "a receipt" > /var/lib/books/live/app/receipt.txt
printf 'WEB_PUSH_PUBLIC_KEY=made-up\nWEB_PUSH_PRIVATE_KEY=made-up\nWEB_PUSH_CONTACT=mailto:help@example.com\n' >> /etc/books/live.env
runuser -u postgres -- psql -qd books_live -c "INSERT INTO users (name, email, password) VALUES ('Kept', 'kept@example.com', 'x')"
systemctl start books-release@test
systemctl start books-release@live
runs test build-4
runs live build-4

step "A backup restores"
backup=$(find "$bucket/backups/live" -mindepth 1 -maxdepth 1 | sort | tail -1)
[[ -f $backup/live.env ]] || fail "the backup has no settings"
tar -xzOf "$backup/files.tar.gz" app/receipt.txt | grep -q 'a receipt' || fail "the backup has no files"
"$here/restore-check.sh" "$backup" || fail "the backup doesn't come back the same"
sed -i 's/^WEB_PUSH_PUBLIC_KEY=.*/WEB_PUSH_PUBLIC_KEY=another/' /etc/books/live.env
"$here/restore.sh" "$backup"
grep -qx 'WEB_PUSH_PUBLIC_KEY=made-up' /etc/books/live.env || fail "the restored phones have another key than the server"
kept=$(runuser -u postgres -- psql -Atd books_live -c "SELECT count(*) FROM users WHERE email = 'kept@example.com'")
[[ $kept == 1 ]] || fail "the restored database lost a person"
page books.localhost > /dev/null || fail "the live copy doesn't open after a restore"
login=$(sed -n 's|^DATABASE_URL=||p' /etc/books/live.env)
psql "$login" -qc 'SELECT count(*) FROM users' > /dev/null || fail "the app can't read the restored database"

"$here/restore.sh" "$backup"
kept=$(runuser -u postgres -- psql -Atc "SELECT count(*) FROM pg_database WHERE datname LIKE 'books_live_before_%'")
[[ $kept == 2 ]] || fail "a second restore removed the first replaced database"

step "A backup, a release and a restore never run at the same time"
stored() { find "$bucket/backups/live" -mindepth 1 -maxdepth 1 | wc -l; }
earlier=$(stored)
exec 8> /run/books-release-live.lock
flock 8
touch "$bucket/hold"
systemctl start --no-block books-backup
sleep 3
[[ $(systemctl is-active books-backup) == activating && ! -e $bucket/held ]] || fail "the backup did not wait for the lock"
exec 8>&-
for _ in {1..30}; do
    [[ ! -e $bucket/held ]] || break
    sleep 1
done
[[ -e $bucket/held ]] || fail "the backup did not run after the lock was free"
! "$here/restore.sh" "$backup" || fail "a restore ran during a backup"
rm "$bucket/hold"
systemctl start books-backup || fail "the backup that waited failed"
(($(stored) > earlier)) || fail "the backup that waited stored nothing"

step "A backup without totals is still a backup, and lets a release go on"
totals_alerts() { grep -c 'Storing the totals of a backup failed.*The backup itself is stored' "$bucket/emails" || true; }
echo 'SELECT 1 / 0;' > /usr/local/share/books/totals.sql
systemctl start books-backup || fail "a backup without totals counts as a failed one"
[[ $(systemctl show --property ExecMainStatus --value books-backup) == 10 ]] || fail "a backup without totals didn't end with 10"
sleep 3
[[ $(totals_alerts) == 1 ]] || fail "the founders got no alert about the totals"
grep -q 'division by zero' "$bucket/emails" || fail "the alert doesn't say why the totals failed"
! grep -q 'books-backup.service failed' "$bucket/emails" || fail "the founders got a second alert"
publish build-5 "$bundle"
point test build-5
point live build-5
systemctl start books-release@test
systemctl start books-release@live
runs live build-5
[[ ! -e /srv/books/live/failed/build-5 ]] || fail "missing totals marked the release as failed"
[[ $(totals_alerts) == 2 ]] || fail "the founders got no alert about the backup of the release"
install -m 0644 "$here/share/books/totals.sql" /usr/local/share/books/totals.sql
backup=$(find "$bucket/backups/live" -mindepth 1 -maxdepth 1 | sort | tail -1)
for file in database.dump files.tar.gz live.env; do
    [[ -s $backup/$file ]] || fail "the backup without totals has no $file"
done
[[ ! -e $backup/totals.txt ]] || fail "the failed totals were kept"

step "A release that was interrupted finishes"
rm /srv/books/live/passed/build-5
systemctl start books-release@live
[[ -e /srv/books/live/passed/build-5 ]] || fail "the interrupted release did not finish"
runs live build-5

step "Everything works"
