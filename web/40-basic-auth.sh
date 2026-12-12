#!/bin/sh
# Runs at container start (nginx's /docker-entrypoint.d): writes the dashboard's one sign-in
# from DASHBOARD_USER and DASHBOARD_PASSWORD as an htpasswd file with a SHA-512 crypt hash.
# With no password, the container refuses to start rather than serve the data unprotected.
set -eu

user="${DASHBOARD_USER:-reviewer}"
if [ -z "${DASHBOARD_PASSWORD:-}" ]; then
  echo "error: set DASHBOARD_PASSWORD (in .env) to sign in to the dashboard" >&2
  exit 1
fi
# The name ends up in a JSON reply (/api/me) and in the services' audit trail: keep it plain.
if ! printf '%s' "$user" | grep -Eq '^[A-Za-z0-9._-]{1,64}$'; then
  echo "error: DASHBOARD_USER must be 1-64 letters, digits, '.', '_' or '-'" >&2
  exit 1
fi

hash=$(printf '%s\n' "$DASHBOARD_PASSWORD" | cryptpw -m sha512 -P 0)
umask 022
printf '%s:%s\n' "$user" "$hash" > /etc/nginx/htpasswd
echo "basic auth: one user, $user"
