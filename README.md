# mono-trader-app

- `frontend/`: SvelteKit + TypeScript
- `backend/`: Rust + Axum

## Development

Run each in its own terminal, from the repo root:

```sh
cd frontend
npm install
npm run dev
```

```sh
cd backend
cargo run
```

The backend listens on http://127.0.0.1:3000; check it with `GET /health`.

The frontend dev server forwards `/api` to the backend, so run both. Local
accounts are stored in `backend/data/app.db`, which Git ignores.

## Tests

```powershell
.\test.ps1          # everything
.\test.ps1 -Quick   # without the browser tests
```

This covers the backend, the Remote Code helper, page types and full browser tests
in Microsoft Edge. Each browser test gets its own copy of the site with an empty
database, so live data is never touched. Stop a running `cargo run` first, because
it locks the file being built. See `AGENTS.md` for where new tests go.

## Deployment

From an administrator PowerShell on the VM, run `.\deploy.ps1`. It needs
everything to be committed first, then builds it, copies it to `C:\mono-trader-app` and restarts the `mono-trader-api`
service on `127.0.0.1:3001`. Accounts are kept in
`C:\mono-trader-app\data\app.db`.

The database is backed up to `C:\mono-trader-backups` daily and before each
deployment, keeping the newest 30. These are on the same disk, so copy them
elsewhere to survive losing it. To restore: stop `mono-trader-api`, delete `app.db`,
`app.db-wal` and `app.db-shm`, copy a backup in as `app.db`, and start the service.

Caddy (`C:\caddy\Caddyfile`) serves `C:\mono-trader-app\www` and forwards
`/api/*` to the service. The backend must stay bound to loopback, because it
trusts the client IP that Caddy sends.

Caddy runs as SYSTEM, so its folder is for administrators only and its admin API is
off (`admin off` in the Caddyfile). `caddy reload` therefore does not work: apply
changes with `Restart-Service caddy`. The folders holding Copilot
(`C:\ProgramData\npm-global`) and Rust (`C:\Rust`) must also be writable only by
administrators, because both are run as administrator. `setup-remote.ps1` checks
Copilot's and stops if it isn't.

Backend settings are environment variables:

| Variable        | Default          |
| --------------- | ---------------- |
| `DATABASE_PATH` | `data/app.db`    |
| `BIND_ADDR`     | `127.0.0.1:3000` |
| `ENV_FILE`      | `../.env`        |

## Administration

Admins manage accounts, roles and whether sign up is open at `/users`. Roles are
labels only; access is controlled by `users.is_admin`. The first admin has to be
set in the database: `UPDATE users SET is_admin = 1 WHERE username = '...'`.

## Discord bot

Admins control the bot at `/discord-bot`. It runs inside the backend and reads
`DISCORD_BOT_TOKEN` from the env file each time it is turned on. To set or change
the token, edit `.env` in this folder, run `.\deploy.ps1`, then turn the bot on.
Use a separate bot for local development so two copies don't answer at once.

To add a slash command, add it to `COMMANDS` and `interaction_create` in
`backend/src/bot.rs`.

## Trading

Admins see the Tradier account the trading bot uses at `/trading`: balances,
positions and recent orders. The backend reads these from the env file on every
page load, and the key never reaches the browser:

| Variable              | Meaning                                                        |
| --------------------- | -------------------------------------------------------------- |
| `TRADIER_API_KEY`     | Tradier access token                                           |
| `TRADIER_ENVIRONMENT` | `sandbox` (default, paper trading) or `live` (real money)       |
| `TRADIER_ACCOUNT_ID`  | Optional; defaults to the key's first account                   |

Sandbox and live keys are different, so `TRADIER_ENVIRONMENT` must match the key.
To set them, edit `.env` in this folder and run `.\deploy.ps1`. The page only reads
from Tradier; nothing places orders yet. The code is in `backend/src/trading.rs`.
Tests point `TRADIER_API_URL` at a stand-in, so they never reach Tradier.

## Remote Code

`/remote-code` lets the site owner (`REMOTE_OWNER` in `.env`) prompt Copilot
with full access to the VM. Run `.\setup-remote.ps1` once, as administrator in your
own terminal, to link an authenticator app and start the helper. Re-run it after
changing `remote/runner.mjs`, or with `-NewKey` to replace the authenticator key.

- The helper checks the code itself, so the website alone cannot unlock it. One
  code covers every chat for 1 hour, then a new one is needed.
- It runs in your Windows session: disconnecting Remote Desktop is fine, but after
  signing out or a reboot you must sign in to Windows again.
- Up to four chats run at once, each a separate Copilot with its own model. They
  share this folder, so avoid having two edit the same files.
- Auto-approve skips every approval in one chat until the page locks. It is off
  again after each unlock, and unfinished work then waits for approval.
- Prompts and decisions are recorded in `C:\mono-trader-remote\audit.log`.
- To turn it off: `Disable-ScheduledTask mono-trader-remote`, then stop the process
  listening on port 3003.
