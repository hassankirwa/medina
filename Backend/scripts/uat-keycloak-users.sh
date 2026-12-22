#!/usr/bin/env bash
# Adds the UAT users of deploy/keycloak/medina-realm.json (emails @medinaremedies.test) to a
# running dev Keycloak that imported the realm before they were added. Keycloak imports the
# realm only once, so without this they cannot sign in. Users that exist are left alone.
# Dev only: it uses the dev Keycloak admin password from deploy/compose.dev.yml.
set -euo pipefail
cd "$(dirname "$0")/.."
container=${KEYCLOAK_CONTAINER:-medina-dev-keycloak-1}
realm=deploy/keycloak/medina-realm.json
k=/opt/keycloak/bin/kcadm.sh
docker exec "$container" $k config credentials --server http://localhost:8080 --realm master \
  --user admin --password admin_dev_only >/dev/null 2>&1
jq -r '.users[] | select(.email | endswith("@medinaremedies.test"))
       | [.email, .firstName, .lastName, .credentials[0].value] | @tsv' "$realm" |
while IFS=$'\t' read -r email first last password; do
  if [ -n "$(docker exec "$container" $k get users -r medina -q "username=$email" -q exact=true --fields id --format csv --noquotes)" ]; then
    echo "exists   $email"
    continue
  fi
  docker exec "$container" $k create users -r medina -s "username=$email" -s "email=$email" \
    -s emailVerified=true -s enabled=true -s "firstName=$first" -s "lastName=$last" >/dev/null 2>&1
  docker exec "$container" $k set-password -r medina --username "$email" --new-password "$password"
  echo "created  $email"
done
