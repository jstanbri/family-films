#!/bin/bash
# Nightly database dump to the NAS; keeps 30 days.
# The films themselves are not backed up here: the originals live on the NAS.
#   crontab:  15 3 * * * /home/james/family-films/backup-db.sh >> /home/james/family-films/backup.log 2>&1
set -euo pipefail
dest=/mnt/nas/backups/family-films
mkdir -p "$dest"
out="$dest/family_films_$(date +%Y%m%d_%H%M).sql.gz"
docker exec family-films-db sh -c 'pg_dump -U "$POSTGRES_USER" "$POSTGRES_DB"' | gzip > "$out.tmp"
gzip -t "$out.tmp"
[ "$(stat -c %s "$out.tmp")" -gt 1000 ] || { echo "$(date -Is) dump suspiciously small, keeping .tmp for inspection" >&2; exit 1; }
mv "$out.tmp" "$out"
find "$dest" -name 'family_films_*.sql.gz' -mtime +30 -delete
echo "$(date -Is) ok $out"
