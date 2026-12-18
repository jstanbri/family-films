# Deploying to the Raspberry Pi (morganpi)

Live at https://family-cine.zapto.org. The Pi is `aarch64` with under 1GB of RAM, so the
image is **cross-compiled on a normal machine** and copied over; it is never built on the Pi.

## Layout on the Pi

| What | Where |
|---|---|
| Stack (compose, `.env`, films) | `~/family-films/` (`.env` is mode 600; a copy is in Bitwarden as `family-films-pi .env`) |
| Reverse proxy | the existing Caddy in `~/repos/startPage` (also serves purposebridge). Its compose file joins the external `familyfilms_web` network, and its `caddy/Caddyfile` has the `family-cine.zapto.org` block from `Caddyfile.family-films`. Originals are in `~/family-films/startpage-backups/` |
| Database | named volume `familyfilms_pgdata`; nightly dump to `/mnt/nas/backups/family-films/` (cron 03:15, 30 days kept) |
| DNS | No-IP; `family-cine.zapto.org` is in `NOIP_HOSTNAMES` in `~/.no-ip/config` |

Nothing publishes a port. The app and database are only reachable through Caddy.

## Ship a new version

```bash
docker build --platform linux/arm64 -t family-films:arm64 backend
docker save family-films:arm64 | ssh morganpi 'docker load'
ssh morganpi 'cd ~/family-films && docker compose up -d app'
```

Migrations run on startup. Config changes: edit `~/family-films/.env`, then `docker compose up -d app`.

## First-time setup (already done)

1. `docker network create familyfilms_web`
2. Copy `docker-compose.yml`, `backup-db.sh`, `.env` to `~/family-films/`; `docker compose up -d db`
3. Restore the database (`pg_dump --exclude-table-data=sessions`) and copy the films into `~/family-films/videos/`
4. `docker compose up -d app`, then add the Caddy block and `networks:` to startPage and `docker compose up -d caddy` there
5. Firebase console: add `family-cine.zapto.org` under Authentication > Settings > Authorized domains

## Gotchas

- **Memory limits do nothing on this Pi** (`cgroup_disable=memory`). Uploads stream to disk, so the app stays small anyway.
- Disk is tight (about 6GB free after the first 26 films). Check `df -h /` before big uploads.
- Git Bash on Windows rewrites `/paths` in `docker` arguments; prefix with `MSYS_NO_PATHCONV=1`.
- startPage's weekly cron (`docker compose pull/build/up`) keeps the Caddy network change, because it lives in its compose file.
