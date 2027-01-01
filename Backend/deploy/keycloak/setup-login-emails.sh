#!/bin/sh
# Prepares a Keycloak realm for Medina's invitation and password-reset emails. Safe to repeat,
# and works on a realm that already exists (the realm file is read only on an empty volume):
#   - a service account that may manage this realm's users and nothing else;
#   - the mail server Keycloak sends through;
#   - Medina's wording for the emails.
# Runs in the Keycloak image. The secret comes from the environment and is never in the realm
# file, which every environment shares.
set -eu

: "${KEYCLOAK_URL:?}" "${KEYCLOAK_ADMIN_PASSWORD:?}" "${KEYCLOAK_CLIENT_SECRET:?}" "${SMTP_HOST:?}" "${SMTP_FROM:?}"
REALM="${KEYCLOAK_REALM:-medina}"
CLIENT="${KEYCLOAK_CLIENT_ID:-medina-user-admin}"
CONFIG=/tmp/kcadm.config
kc() { cmd="$1"; shift; /opt/keycloak/bin/kcadm.sh "$cmd" "$@" --config "$CONFIG"; }

# kcadm reads the password from KC_CLI_PASSWORD, so it is not in the process list.
export KC_CLI_PASSWORD="$KEYCLOAK_ADMIN_PASSWORD"
kc config credentials --server "$KEYCLOAK_URL" --realm master --user "${KEYCLOAK_ADMIN:-admin}"

id=$(kc get clients -r "$REALM" -q clientId="$CLIENT" --fields id --format csv --noquotes)
if [ -z "$id" ]; then
  kc create clients -r "$REALM" -s clientId="$CLIENT" -s enabled=true
  id=$(kc get clients -r "$REALM" -q clientId="$CLIENT" --fields id --format csv --noquotes)
fi
kc update "clients/$id" -r "$REALM" -f - <<JSON
{
  "name": "Medina user administration",
  "description": "Medina's worker: creates logins for invited people and emails set-password links.",
  "publicClient": false,
  "serviceAccountsEnabled": true,
  "standardFlowEnabled": false,
  "implicitFlowEnabled": false,
  "directAccessGrantsEnabled": false,
  "secret": "$KEYCLOAK_CLIENT_SECRET"
}
JSON
# manage-users covers creating, reading and emailing users; no realm or client settings.
kc add-roles -r "$REALM" --uusername "service-account-$(echo "$CLIENT" | tr '[:upper:]' '[:lower:]')" \
  --cclientid realm-management --rolename manage-users --rolename view-users

auth=false
[ -n "${SMTP_USERNAME:-}" ] && auth=true
kc update "realms/$REALM" -f - <<JSON
{
  "emailTheme": "medina",
  "smtpServer": {
    "host": "$SMTP_HOST",
    "port": "${SMTP_PORT:-587}",
    "from": "$SMTP_FROM",
    "fromDisplayName": "${SMTP_FROM_NAME:-Medina}",
    "starttls": "${SMTP_STARTTLS:-true}",
    "ssl": "${SMTP_SSL:-false}",
    "auth": "$auth",
    "user": "${SMTP_USERNAME:-}",
    "password": "${SMTP_PASSWORD:-}"
  }
}
JSON
rm -f "$CONFIG"
echo "realm $REALM: $CLIENT may manage users; email goes through $SMTP_HOST"
