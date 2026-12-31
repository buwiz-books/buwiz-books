#!/usr/bin/env bash
set -euo pipefail

# The same version as the PostgreSQL service of the Rust job: an older pg_dump refuses a newer server.
version=18
key=/usr/share/postgresql-common/pgdg/apt.postgresql.org.asc

sudo install -d "$(dirname "$key")"
sudo curl -fsSL https://www.postgresql.org/media/keys/ACCC4CF8.asc -o "$key"
codename=$(. /etc/os-release && echo "$VERSION_CODENAME")
echo "deb [signed-by=$key] https://apt.postgresql.org/pub/repos/apt $codename-pgdg main" |
    sudo tee /etc/apt/sources.list.d/pgdg.list > /dev/null
sudo apt-get update -qq
sudo apt-get install -y -qq "postgresql-client-$version"

# The commands in /usr/bin can pick another installed version.
bin=/usr/lib/postgresql/$version/bin
for tool in pg_dump pg_restore psql; do
    "$bin/$tool" --version | grep -q "(PostgreSQL) $version\."
done
echo "$bin" >> "${GITHUB_PATH:-/dev/stdout}"
