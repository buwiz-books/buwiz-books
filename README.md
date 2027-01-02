# Books

Multi-workspace double-entry accounting built with **Laravel for Rust**, **Inertia React**, **Vite Plus**, **Tailwind CSS**, and **PostgreSQL** (with strict Row-Level Security).

<p align="center">
  <img src="docs/assets/banner.png" alt="Books Workspace Overview" width="100%" />
</p>

## What's Included

- **Multi-workspace tenancy** (`/w/{slug}/...`) with strict PostgreSQL RLS and five roles (`owner`, `admin`, `accountant`, `bookkeeper`, `viewer`)
- **Chart of Accounts & BIR metadata** with industry presets, CSV import, and category mappings
- **Exact decimal-string ledger** (`NUMERIC(20,8)` / BigInt minor units): Pay In, Pay Out, Transfer, Journal Entry, Draft/Post, Amend, Void, and multi-currency FX
- **Bank reconciliation & period close** with CSV statement import, side-by-side matching, ignore/restore, finalize/reopen, and timezone-aware period locks
- **Core financial reports** (Trial Balance, Profit & Loss, Balance Sheet, General Ledger, Cash Flow) with CSV export and print view
- **Tax export, webhooks & realtime**: `buwiz-forms` BIR tax summary export ([format](docs/buwiz-forms-export.md)), scoped `tax:read` API tokens, signed outbound webhooks with delivery log & replay, and private Reverb realtime updates

---

## Getting Started (Development)

### One-command setup

Ubuntu:

```bash
scripts/setup.sh          # PostgreSQL 18, Poppler, npm deps, .env, key, migrations, demo data
scripts/setup.sh --start  # same, then start the dev stack and Reverb
```

macOS:

```bash
scripts/setup-macos.sh
scripts/setup-macos.sh --start
```

Windows PowerShell:

```powershell
powershell -ExecutionPolicy Bypass -File scripts\setup-windows.ps1
powershell -ExecutionPolicy Bypass -File scripts\setup-windows.ps1 -Start
```

All three paths initialize `.env`, install npm dependencies, generate the app key, run migrations, and seed demo data. Rust `1.99+` and Node.js `24+` (or `22.18+`) are required before running them. Ubuntu additionally requires sudo access; macOS requires Homebrew; Windows requires PowerShell and winget 1.5+, and the PostgreSQL/Poppler package installations may require administrator approval.

The Ubuntu script creates an isolated PostgreSQL cluster (`18/books`, port 55432) that grants the invoking OS user database admin rights through Unix-socket peer authentication, with no database password or TCP listener. The macOS script creates a user-local PostgreSQL 18 cluster under `~/Library/Application Support/Books/postgresql-18`, listens only on its Unix socket, and uses a generated local SCRAM password. The Windows script extracts missing PostgreSQL 18 binaries into user-local state with the PostgreSQL installer's extract-only mode, creates a user-local cluster under `%LOCALAPPDATA%\Books\postgresql-18`, listens only on `127.0.0.1:55432`, and uses a generated local SCRAM password. Generated passwords are local development secrets stored in the user-local cluster state and `.env`; they are not committed or shared. These setups are for local development only.

Re-run as the same user; use the manual steps for a custom environment. The scripts refuse preexisting custom `.env`/database configuration rather than replacing it. Because dotenv loaders can keep the first assignment for a key, duplicate `APP_ENV`, `DATABASE_URL`, or `ADMIN_DATABASE_URL` assignments are refused before any dependency or database mutation instead of guessing which value is effective. BOM-encoded `.env` files are also refused because a hidden byte-order mark can otherwise make shell validation and dotenv parsing disagree about the first assignment. Sign in at `http://localhost:8000` as `demo@books.local` / `password` (override with `DEMO_SEED_PASSWORD`).

### Prerequisites

- **Rust** `1.99+` (edition 2024)
- **Node.js** `24+` (or `22.18+`) with `npm`
- **PostgreSQL** `18`

### 1. Install dependencies & configure `.env`

```bash
git clone https://github.com/buwiz-books/buwiz-books.git
cd buwiz-books

cp .env.example .env
npm ci
```

Update `DATABASE_URL` (and `ADMIN_DATABASE_URL`, which can match `DATABASE_URL` in local development) in `.env` to point to your local PostgreSQL database.

### 2. Generate app key & run migrations

```bash
cargo run -- key:generate
cargo run -- migrate
```

### 3. Start the development stack

```bash
npm run dev
```

This runs four processes concurrently:
- **App server** (`cargo run`) at `http://localhost:8000`
- **Queue worker** (`cargo run -- queue:work`, with every queue the app uses)
- **Scheduler** (`cargo run -- schedule:work`)
- **Vite Plus dev server** (`vp dev`)

After you sign up, the app emails you a 6-digit code, and you need it before you can create a workspace. With `MAIL_MAILER=log` (the default), the email is in the app server's log instead.

To enable live WebSocket updates locally, set `REVERB_APP_ID`, `REVERB_APP_KEY`, and `REVERB_APP_SECRET` in `.env` and start Reverb in a second terminal:

```bash
cargo run -- reverb:start
```

### Verification

```bash
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test

npm run types:check
npm run check
npm run test:frontend
npm run build
```

`tests/backup_restore.rs` needs `pg_dump`, `pg_restore` and `psql` on your `PATH`, in the major version of the PostgreSQL server that you test on: 18 with the setup scripts above.

---

## Deploying to Production

[`deploy/`](deploy/README.md) sets up a server on Amazon with a test copy, a live copy, daily backups and automatic releases. The steps below are for any other server.

### 1. Build assets & release binary

Set your production `VITE_REVERB_*` variables before building so the browser client bundles the production WebSocket host/port/scheme:

```bash
npm ci
VITE_REVERB_APP_KEY="$REVERB_APP_KEY" \
VITE_REVERB_HOST="ws.example.com" \
VITE_REVERB_PORT="443" \
VITE_REVERB_SCHEME="https" \
npm run build

cargo build --release
```

> If you enable Inertia SSR (`INERTIA_SSR=true`), run `npm run build:ssr` and run `npm run ssr` (`node bootstrap/ssr/app.js`) alongside the app binary.

### 2. Configure PostgreSQL with strict RLS

Migrations create the `app_runtime` role (`NOLOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOBYPASSRLS`) and enable `FORCE ROW LEVEL SECURITY` on all tenant tables.

1. Run migrations once per deploy as a superuser, and use the same login every time. A table that another login creates may not be open to `app_runtime`, and creating a workspace runs a trigger with the migration login's rights:

```bash
DATABASE_URL="postgres://<migrator>:<password>@<host>:5432/books" \
./target/release/books migrate --force
```

   If you already migrate with a login that isn't a superuser, keep using it, and run this as a superuser:

```sql
ALTER ROLE <migrator> CREATEROLE BYPASSRLS;
GRANT SET ON PARAMETER app.internal_statement_line_external_id_audit TO <migrator>;
```

   The login always needs `BYPASSRLS`. Leave out the other rights when it doesn't need them:

   - `CREATEROLE`, if the roles `app_runtime`, `app_assistant_view_owner` and `app_assistant_readonly` already exist on this server.
   - The `GRANT SET ON PARAMETER` line, if the migration `2026_12_24_000001_enforce_extraction_commit_readiness` already ran on this database.

   If another login created the role `app_assistant_view_owner` on this server, also run `GRANT app_assistant_view_owner TO <migrator> WITH SET TRUE, INHERIT TRUE;`.

2. Create a dedicated **non-owner** login role for runtime traffic that inherits `app_runtime` (without `BYPASSRLS`):

```sql
CREATE ROLE books_app LOGIN PASSWORD '<strong-password>' NOSUPERUSER NOCREATEDB NOCREATEROLE NOBYPASSRLS;
GRANT app_runtime TO books_app;
GRANT app_assistant_readonly TO books_app;
```

   The second grant lets the assistant answer questions with read-only queries. On a server that already has `books_app`, run it once.

3. Create a second **non-owner** login role for the work that isn't limited to one workspace: finding and creating workspaces, membership checks, invitations, API tokens, inbound webhooks, AI routing and usage, and the scheduled tasks. Run this as a superuser:

```sql
CREATE ROLE books_admin LOGIN PASSWORD '<strong-password>' NOSUPERUSER NOCREATEDB NOCREATEROLE BYPASSRLS;
GRANT app_runtime TO books_admin;
```

   It needs both: the grant gives it access to the tables, and `BYPASSRLS` lets it see every workspace.

   If `ADMIN_DATABASE_URL` already names another login that isn't a superuser, give it the same rights before you deploy. Without `app_runtime`, every page fails for people who are signed in. Without `BYPASSRLS`, their workspaces seem to be gone, and the scheduled tasks find nothing:

```sql
ALTER ROLE <admin-login> BYPASSRLS;
GRANT app_runtime TO <admin-login>;
```

   If the app already runs with that login, restart the server and the workers afterwards. Connections that are already open can keep hiding the workspaces.

4. Point `DATABASE_URL` at `books_app` so every workspace query is enforced by PostgreSQL RLS, and point `ADMIN_DATABASE_URL` at `books_admin`. If `ADMIN_DATABASE_URL` is missing or the same as `DATABASE_URL`, the app starts, but nobody can create or open a workspace.

With `APP_ENV=production`, the HTTP server, the queue workers and the scheduler check the `DATABASE_URL` login when they start. They stop with a message if it is a superuser or has `BYPASSRLS`. Other commands, such as `migrate`, are not checked.

### 3. Production environment variables

Generate a dedicated production key (`./target/release/books key:generate --show`) and configure:

| Variable | Value |
| --- | --- |
| `APP_ENV` | `production` |
| `APP_DEBUG` | `false` |
| `APP_KEY` | Unique production key from `key:generate --show`. It also encrypts the keys of two-factor sign-in, so to change it, keep the old one in `APP_PREVIOUS_KEYS` |
| `APP_URL` | `https://books.example.com`. The links in emails start with it |
| `DB_CONNECTION` | `postgres` |
| `DATABASE_URL` | Non-owner `books_app` (`app_runtime`) connection string |
| `ADMIN_DATABASE_URL` | `books_admin` (`app_runtime` with `BYPASSRLS`) connection string |
| `SESSION_DRIVER` | `database` |
| `CACHE_STORE` | `database` |
| `QUEUE_CONNECTION` | `database` |
| `BROADCAST_CONNECTION` | `reverb` |
| `REVERB_APP_ID`, `REVERB_APP_KEY`, `REVERB_APP_SECRET` | Production Reverb credentials |
| `REVERB_HOST`, `REVERB_PORT`, `REVERB_SCHEME` | Public WebSocket endpoint (`443` / `https` behind TLS) |
| `MAIL_MAILER`, `MAIL_FROM_ADDRESS`, `RESEND_API_KEY` | Transactional email (email confirmation, Email OTP, password links & workspace invitations). Set `MAIL_MAILER` to `resend` or `ses`: without it, nobody gets an email, and new people can't create or join a workspace. `MAIL_FROM_ADDRESS` must use a domain or address that you verified at Resend or SES. `ses` needs `AWS_DEFAULT_REGION`, and `AWS_ACCESS_KEY_ID` and `AWS_SECRET_ACCESS_KEY` unless the server has an IAM role |
| `BOOKS_FOUNDERS` | The email addresses of the people who run the server, with commas between them. They can create an account without an invitation, at `/register`, and only they can create a workspace. Without it, nobody can open the first workspace |

These switches are optional. Leave them out for step 1 of the [plan](docs/plans/blueprint/steps/step-1.md):

| Switch | What it does | In step 1, on a live server |
| --- | --- | --- |
| `BOOKS_SIGN_UP` | `open` lets anyone create an account and workspaces | Only invited people can create an account |
| `BOOKS_AI_SERVER_DAILY_LIMIT_USD` | The most that the AI may cost all workspaces together in one day, which starts at midnight UTC. Each workspace also has its own daily limit in the AI settings, which starts at 1.00. The lowest limit holds | `5` |
| `BOOKS_AI_BUSINESS_DAILY_MAX_USD` | The most that the AI may cost one workspace in one day, whatever its admins type in the AI settings. The day starts at midnight in the time zone of the workspace. In one UTC day a workspace reserves at most twice this amount, and it counts for the limit of the server with at most twice this amount | `1.00` |
| `BOOKS_ASSISTANT_CHAT` | `true` opens the chat, `false` closes it: its messages, threads, runs, memories, reports, name search and draft entries. The items to review on the overview and the approval of a bank match work either way. Chat runs that are already queued when the chat is closed still finish; they call no model. It is open on a local machine | Closed |
| `BOOKS_ASSISTANT_PLANNING` | `false` stops the AI from working out typed questions in the chat | On, but the chat is closed |
| `BOOKS_ASSISTANT_DRAFT_WRITES` | `true` lets the chat save drafts and matches after an approval | Off |
| `BOOKS_ACTIVITY_PILOT` | `true` tries unreleased chat activities. It only works on a local machine | Off |
| `WEB_PUSH_PUBLIC_KEY`, `WEB_PUSH_PRIVATE_KEY`, `WEB_PUSH_CONTACT` | The app knocks on the phone of the person who closes a shop, at closing time and once more at 8 in the morning. See [how to make the keys](#knocks-on-phones). Push is off until all three are set, the two keys belong together and the contact is on a public domain | Off: the person who closes gets a mail |
| `BOOKS_QUICKBOOKS_MIGRATION` | `true` offers the move from QuickBooks | Hidden, until the move is finished |

A workspace can also turn off each AI job for itself in the AI settings. The AI only calls models with both token prices, so add the prices from the provider's price page there. The limits count with the prices that admins type: a model whose two prices are 0 counts as free for every money limit.

How the limits for the AI work:

- Decided: held money counts as used. A call is refused with the day limit when what is final, what calls in progress hold and its own estimate do not fit together. The limit is a promise never to pass the amount, and there is one answer instead of two. The price: near the limit a call can be refused a few minutes before a running call ends and frees room.
- Decided: a model that a money limit refuses (the day of the workspace, the day of the server or the budget of the month) is skipped and the next model is asked, so a cheaper or free model still helps. For one request, a money limit (or a missing price) is the answer only when no model was asked. When a model was asked and failed, its error is the answer, and a refused model after it changes nothing. A model that does not support the request counts as not asked. The price: the answer can come from a model lower in the list. The monthly cap on requests counts requests, not money, and stops at once.
- Decided: an error of a model that was asked always wins over a refusal that asked no model. When the two jobs of a bank import, the decision models and then the text models, both give no result, its rows show, in this order: (a) the error of the text job when it asked a model; (b) else the error of the decision job when it asked a model; (c) else a limit when either job was refused by one (the decision job's first): a money limit or the monthly cap on requests, which prices cannot lift; else a missing price when either job had it, else the configuration answer (not set up, not supported or switched off). A decision job that the monthly cap stops shows the cap at once, because the text job meets the same cap. In the table, each cell names the job whose answer the rows show:

  | decision \ text | asked and failed | money limit or request cap | no price | configuration |
  | --- | --- | --- | --- | --- |
  | asked and failed | text | decision | decision | decision |
  | money limit or request cap | text | decision | decision | decision |
  | no price | text | text | no price | decision |
  | configuration | text | text | text | text when the decision job is not set up or not supported, else decision |

- Decided: a job's own models (its task override) are the admin's choice of where its data goes. When that override has models that could be used but all of them lack a price, the job answers `no_price` and no model of the default chain is asked. Inside one chain, a model without a price is skipped for the next model of the same chain, which the admin put there as its fallback. The default chain is used only when the job has no override, or its override names no usable model for a reason other than the price.

#### Knocks on phones

Make the two keys once for each server, and put both lines where the server reads its environment variables:

```bash
./target/release/books push:keys
```

The command shows the keys and saves them nowhere. Keep the private key like a password. Set `WEB_PUSH_CONTACT` to an address where the makers of phones can reach you, such as `mailto:help@example.com`: a `mailto:` or `https:` address with a public domain. The server does not start with a key that is not whole.

Keep the same keys for good: a phone takes knocks only from the key it was added with. After a change no phone of before is on the list, a mail asks instead, and every person adds their phone again. Two keys of different runs of `push:keys`, or a contact that nobody can reach, turn push off, and the log says so.

#### When a statement read stops at a limit

Decided: a statement read ends as failed with a money limit's reason and sentence when a money limit's refusal is the answer for a request of a page: no other model of the chain answered. This holds for the first request of a page, the repair of an unusable reply, and the larger request after a cut-off reply. When a limit refused one model and another model of the chain was asked and answered, the page is what that answer makes it, usable or not, exactly as for any page of any read: the one rule for the chain is that a refused model is skipped. Price: such a page can be stored as failed while the read goes on, as a page that a model answers badly always could.

After a read that a money limit ended, the next upload of the file reads it again from the first page, as after any other failed read. Price: pages that were already read are paid again; keeping them across days is a later change.

Before the first page is asked, a statement read checks all its pages together on every model of the chain that could be asked, in order (a model whose key the provider refused does not count), and starts when they fit one of them. A model whose two prices are 0 always fits. The models that cannot pay for all pages move to the end of the chain for this read, in their old order, behind the models that fit. So a model that fits is asked first, and when it cannot answer any more, for any reason, the next model of the chain is asked, and at the end the ones that were moved. A model whose key the provider refused comes last, as in any chain. Each request still reserves its own longest answer, so a dear model that does not fit the day is refused as in any call. Price: when the models that fit fail, a dear model can use the money that the check counted on. Nothing is stored: a read that starts again checks the pages that are left, and uses the chain in its old order when they fit no model. When no model fits, the read fails at once and sends nothing, so no page is paid twice: with its own reason and sentence (`too_many_pages`) when no model fits a whole day's limit (of the business or of the server), because no later day can finish it, and with the day-limit reason and sentence when a model would fit a whole day but none fits what is left today.

The check is one formula for every limit, what is left today and a whole day, of the business and of the server. A file of n pages fits a model when (typical use of n - 1 pages) + (the full reservation of one request) is within the limit. The typical use of a page is its text and picture as input, plus 2,000 tokens for the answer, which is a page with about 30 rows, plus 2,000 tokens for thinking on a model that thinks before it answers, because thinking is billed as output. A picture counts by its size on Anthropic and Gemini, and 25,000 tokens on the others, whose count depends on the model. The full reservation is what each single request reserves: 25,000 tokens for the picture and the longest answer. So when every page costs what is typical, the last page can still be reserved. Price: when pages cost more than is typical, or other calls use money while the read runs, the read can stop at a later page; then the one rule holds (failed, read again from the first page).

Put the connection settings in the URLs, including the host and the user name, such as `?sslmode=verify-full&sslrootcert=/etc/ssl/db-ca.pem`. Without a host, the app connects to `localhost` over TCP; for a Unix socket, name its folder, such as `postgres:///books?host=/run/postgresql&user=books_app`. The app ignores a setting it doesn't know, such as `ssl-ca`, `hostaddr` or `options[...]`, without a warning. It doesn't read `PGSSLMODE`, other `PG*` variables, or `.pgpass`.

### 4. Run the processes

Run under a process supervisor (systemd, Docker/Compose, or your PaaS) with the folders `public/` (with `public/build/`), `lang/` and `resources/views/` deployed alongside the binary. `public/` holds the icon and the service worker of the app on a phone, and `lang/` holds the Tagalog texts. The server and the queue workers stop if PostgreSQL isn't ready when they start, so let the supervisor restart them after a few seconds (systemd: `Restart=always` and `RestartSec=5`):

```bash
# HTTP server (listens on :8000 by default)
./target/release/books

# Queue worker for outgoing webhooks, which can wait 10 seconds for each receiver
./target/release/books queue:work --queue webhooks --concurrency 4

# Queue worker for short jobs (approved proposals, staging of read statements, broadcasts, mail)
./target/release/books queue:work --queue proposals,default,ingestion --concurrency 4

# Queue worker for AI jobs (statement reads, assistant runs), which can take minutes each
./target/release/books queue:work --queue ai

# Realtime WebSocket server (or use a managed Reverb service)
./target/release/books reverb:start
```

Keep the webhooks and the AI jobs in workers of their own. An approved proposal has two minutes to start; the scheduler queues it again when it misses that, and marks it as failed after three tries.

Run the scheduler every minute from cron, on one server only:

```cron
* * * * * cd /path/to/books && ./target/release/books schedule:run >> /dev/null 2>&1
```

It asks at closing time how the day was, sends the messages that wait, retries work that a stopped worker left behind, queues webhook deliveries that have no job, and removes expired statement files and assistant threads. Start all three queue workers before you add it.

If someone with two-factor sign-in lost both their phone and their recovery codes, check that the request comes from them, and then turn it off. If somebody else turned it on, the owner must set a new password first, or that person can do it again:

```bash
./target/release/books two-factor:reset person@example.com
```

### 5. Reverse proxy & TLS

Place a TLS-terminating reverse proxy (Caddy, Nginx, or a cloud load balancer) in front of the app:
- Forward HTTPS traffic for `APP_URL` to the app server (`127.0.0.1:8000`) with the public `Host`, `X-Forwarded-For` and `X-Forwarded-Proto: https`. Without the public `Host`, every page answers `400 Bad Request`. Without `https`, people can land on the wrong page after they save a form. Caddy passes `Host` on by default; Nginx needs `proxy_set_header Host $host;`.
- The app only trusts the `X-Forwarded-*` headers from `127.0.0.1` and `::1`. If your proxy connects from another address, as it usually does when the app or the proxy runs in a container, add that address to `trust_proxies` in `src/app.rs` and build again.
- Set `SERVER_IDLE_TIMEOUT` to more seconds than the proxy keeps an idle connection to the app open, so it never reuses one that the app is closing. The default of `75` suits Nginx (60 seconds). Caddy keeps them for 2 minutes, so set it to `150` there.
- Proxy WebSocket upgrade requests (`Upgrade` / `Connection` headers) for `REVERB_HOST` to Reverb (`127.0.0.1:8080`).

## License

MIT — see [LICENSE.md](LICENSE.md).
