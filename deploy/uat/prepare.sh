#!/usr/bin/env bash
# Prepares the UAT stack on the server: writes .env (random secrets, once) and
# realm.uat.json (the dev realm pointed at the UAT web address). Safe to re-run.
#   APP_HOST=uat.example.com AUTH_HOST=auth.uat.example.com ./prepare.sh
set -euo pipefail
cd "$(dirname "$0")"

if [[ ! -f .env ]]; then
  : "${APP_HOST:?set APP_HOST}" "${AUTH_HOST:?set AUTH_HOST}"
  rand() { head -c 32 /dev/urandom | base64 | tr -dc 'A-Za-z0-9' | head -c 24; }
  umask 077
  cat > .env <<EOF
APP_HOST=${APP_HOST}
AUTH_HOST=${AUTH_HOST}
POSTGRES_PASSWORD=$(rand)
KEYCLOAK_ADMIN_PASSWORD=$(rand)
MAILPIT_UI_AUTH=uat:$(rand)
EOF
  echo "wrote .env"
fi
set -a; . ./.env; set +a

sed -e "s#http://localhost:5173#https://${APP_HOST}#g" \
    -e 's#"displayName": "Medina Remedies (development)"#"displayName": "Medina Remedies (UAT)"#' \
    ../../Backend/deploy/keycloak/medina-realm.json > realm.uat.json
chmod 644 realm.uat.json  # Keycloak runs as uid 1000 and must read it
echo "wrote realm.uat.json for https://${APP_HOST}"
