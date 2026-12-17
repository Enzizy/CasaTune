#!/bin/sh
# Nightly CasaTune backup: database dump, recordings snapshot and the .env.
#
# Run from cron (see the Backups section in README.md):
#   30 19 * * * root /opt/casatune/deploy/backup.sh >> /var/log/casatune-backup.log 2>&1
#
# Keeps BACKUP_KEEP_DAYS (default 14) days in BACKUP_DIR (default
# /var/backups/casatune). Recording snapshots hard-link files that didn't
# change, so each extra day only costs what's new.
#
# These copies sit on the same disk as the server, so they protect against
# mistakes and corruption, not against losing the machine. Copy BACKUP_DIR
# somewhere else too (another server, S3, a NAS) for that.
#
# Restore, from /opt/casatune/deploy:
#   database:   docker compose exec -T postgres pg_restore -U casatune -d casatune --clean --if-exists < db-STAMP.dump
#   recordings: docker compose stop storage
#               rsync -a --delete BACKUP_DIR/storage-STAMP/ "$(docker volume inspect -f '{{.Mountpoint}}' casatune_storage)/"
#               docker compose start storage
set -eu

DEPLOY_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
BACKUP_DIR=${BACKUP_DIR:-/var/backups/casatune}
KEEP_DAYS=${BACKUP_KEEP_DAYS:-14}
STAMP=$(date -u +%Y%m%d-%H%M)

umask 077
mkdir -p "$BACKUP_DIR"
cd "$DEPLOY_DIR"
log() { echo "$(date -u +%FT%TZ) $*"; }

# 1. Database: a consistent dump while the app keeps running.
log "dumping database"
nice -n 10 docker compose exec -T postgres pg_dump -U casatune -Fc casatune > "$BACKUP_DIR/db-$STAMP.dump.part"
mv "$BACKUP_DIR/db-$STAMP.dump.part" "$BACKUP_DIR/db-$STAMP.dump"

# 2. Recordings (object storage volume), unchanged files hard-linked to the last snapshot.
SRC=$(docker volume inspect -f '{{.Mountpoint}}' casatune_storage)
LAST=$(ls -1d "$BACKUP_DIR"/storage-* 2>/dev/null | tail -n 1 || true)
log "snapshotting recordings"
if [ -n "$LAST" ]; then
  nice -n 10 ionice -c3 rsync -a --delete --link-dest="$LAST" "$SRC/" "$BACKUP_DIR/storage-$STAMP/"
else
  nice -n 10 ionice -c3 rsync -a --delete "$SRC/" "$BACKUP_DIR/storage-$STAMP/"
fi

# 3. Settings and secrets, needed to rebuild the server.
cp "$DEPLOY_DIR/.env" "$BACKUP_DIR/env-$STAMP"

# Drop anything older than KEEP_DAYS.
find "$BACKUP_DIR" -maxdepth 1 \( -name 'db-*' -o -name 'env-*' -o -name 'storage-*' \) -mtime +"$KEEP_DAYS" -exec rm -rf {} +

log "done: $(du -sh "$BACKUP_DIR" | cut -f1) in $BACKUP_DIR"
