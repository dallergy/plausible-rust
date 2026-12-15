#!/bin/sh
set -e

if [ "$1" = 'run' ]; then
      # Bring the database up to date before starting, so the image works
      # without a `db migrate` step in front of it (e.g. on container
      # platforms that only run the default command). Migrations take an
      # advisory lock, so several replicas can start at once.
      # Set SKIP_MIGRATIONS=true to manage migrations yourself.
      if [ "$SKIP_MIGRATIONS" != 'true' ]; then
            # creating the database needs rights a managed database may not
            # grant; if it already exists, that is fine
            /app/createdb.sh || echo "warning: could not check or create the database, migrating anyway"
            /app/migrate.sh
      fi
      exec /app/bin/plausible start

elif [ "$1" = 'db' ]; then
      exec /app/"$2".sh
 else
      exec "$@"

fi

exec "$@"
