#!/usr/bin/env bash
# Creates or updates the plausible-rs app on bunny.net Magic Containers.
# One app, two containers sharing localhost (Postgres + plausible-rs), one volume for
# Postgres data, and a CDN endpoint in front of plausible-rs.
#
# Required env: BUNNYNET_API_KEY, IMAGE_TAG, POSTGRES_PASSWORD, SECRET_KEY_BASE
# Optional env: BASE_URL, MAXMIND_LICENSE_KEY, MAXMIND_EDITION (GeoLite2-City),
#               SITES ("a.com:Asia/Kolkata,b.org"), ADMIN_API_KEY (Stats API key, 32+ chars),
#               APP_NAME (plausible-rs), IMAGE (ghcr.io/dallergy/plausible-rust),
#               BUNNY_REGION (auto: first of IN, SG, DE), VOLUME_GB (10),
#               BUNNY_CREATE_APP (true to create the app when none runs our image)
set -euo pipefail

API=https://api.bunny.net/mc
APP_NAME=${APP_NAME:-plausible-rs}
IMAGE=${IMAGE:-ghcr.io/dallergy/plausible-rust}
VOLUME_GB=${VOLUME_GB:-10}
: "${BUNNYNET_API_KEY:?}" "${IMAGE_TAG:?}" "${POSTGRES_PASSWORD:?}" "${SECRET_KEY_BASE:?}"

api() { # method path [json-body]
  local method=$1 path=$2 body=${3:-}
  local args=(-sS -X "$method" -H "AccessKey: $BUNNYNET_API_KEY" -H "Accept: application/json"
              -w '\n%{http_code}')
  [[ -n $body ]] && args+=(-H "Content-Type: application/json" --data-binary "$body")
  local out code
  out=$(curl "${args[@]}" "$API$path")
  code=${out##*$'\n'}
  out=${out%$'\n'*}
  if [[ $code != 2* ]]; then
    echo "bunny API $method $path failed: HTTP $code" >&2
    echo "$out" >&2
    return 1
  fi
  printf '%s' "$out"
}

img_host=${IMAGE%%/*}
img_rest=${IMAGE#*/}
img_ns=${img_rest%/*}
img_name=${img_rest##*/}

registries=$(api GET /registries)
registry_id() { # host substring
  jq -r --arg h "$1" '[(.items // .)[] | select((.hostName // "" | ascii_downcase) | contains($h))][0].id // empty' <<<"$registries"
}
APP_REGISTRY=$(registry_id "$img_host")
DOCKERHUB_REGISTRY=$(registry_id docker)
if [[ -z $APP_REGISTRY || -z $DOCKERHUB_REGISTRY ]]; then
  echo "Could not find registries for $img_host and Docker Hub. Available:" >&2
  jq -c '[(.items // .)[] | {id, displayName, hostName}]' <<<"$registries" >&2
  exit 1
fi

# Find the app to update: by name, or else the app (whatever its name, e.g. one made in the
# Bunny dashboard) that has a container running our image.
apps=$(api GET /apps)
echo "Apps on this account:"
jq -c '[(.items // .)[] | {name, id}]' <<<"$apps"
app_id=$(jq -r --arg n "$APP_NAME" '[(.items // .)[] | select(.name == $n)][0].id // empty' <<<"$apps")
container_id=""
find_container() { # app id -> id of the container running $img_name
  api GET "/apps/$1" | jq -r --arg img "$img_name" \
    '[(.containerTemplates // [])[] | select((.imageName // "") == $img or ((.image // "") | contains("/" + $img)))][0].id // empty'
}
if [[ -n $app_id ]]; then
  container_id=$(find_container "$app_id")
else
  for id in $(jq -r '(.items // .)[].id' <<<"$apps"); do
    c=$(find_container "$id")
    if [[ -n $c ]]; then app_id=$id; container_id=$c; break; fi
  done
fi

if [[ -n $app_id && -n $container_id ]]; then
  echo "Updating app $app_id, container $container_id to $IMAGE:$IMAGE_TAG"
  api PATCH "/apps/$app_id/containers/$container_id" \
    "$(jq -nc --arg tag "$IMAGE_TAG" '{imageTag: $tag}')" >/dev/null
  echo "Updated."
  exit 0
fi
if [[ -n $app_id ]]; then
  echo "App $APP_NAME ($app_id) has no container running $img_name; not changing it." >&2
  exit 1
fi
if [[ ${BUNNY_CREATE_APP:-false} != true ]]; then
  echo "No app runs $IMAGE. Set BUNNY_CREATE_APP=true (repo variable) to create $APP_NAME." >&2
  exit 1
fi

if [[ -z ${BUNNY_REGION:-} ]]; then
  regions=$(api GET /regions | jq -r '[(.items // .)[] | (.id // .regionId // .code // empty) | tostring] | join(" ")')
  echo "Available regions: $regions"
  for r in IN SG DE; do
    if [[ " $regions " == *" $r "* ]]; then BUNNY_REGION=$r; break; fi
  done
  BUNNY_REGION=${BUNNY_REGION:-DE}
fi
echo "Creating $APP_NAME in region $BUNNY_REGION"

body=$(jq -nc \
  --arg name "$APP_NAME" --arg region "$BUNNY_REGION" --argjson gb "$VOLUME_GB" \
  --arg dh "$DOCKERHUB_REGISTRY" --arg ar "$APP_REGISTRY" \
  --arg ns "$img_ns" --arg img "$img_name" --arg tag "$IMAGE_TAG" \
  --arg pgpw "$POSTGRES_PASSWORD" --arg skb "$SECRET_KEY_BASE" \
  --arg sites "${SITES:-}" --arg akey "${ADMIN_API_KEY:-}" \
  --arg base "${BASE_URL:-}" --arg mmkey "${MAXMIND_LICENSE_KEY:-}" \
  --arg mmed "${MAXMIND_EDITION:-GeoLite2-City}" '
{
  name: $name,
  runtimeType: "shared",
  deploy: true,
  terminationGracePeriodSeconds: 30,
  autoScaling: {min: 1, max: 1},
  regionSettings: {allowedRegionIds: [$region], requiredRegionIds: [$region], maxAllowedRegions: 1},
  volumes: [{name: "pgdata", size: $gb}],
  containerTemplates: [
    {
      name: "postgres",
      imageRegistryId: $dh, imageNamespace: "library", imageName: "postgres", imageTag: "17-alpine",
      entryPoint: {argumentsArray: ["postgres", "-c", "shared_buffers=64MB", "-c", "work_mem=8MB",
                                    "-c", "maintenance_work_mem=32MB", "-c", "max_connections=20"]},
      environmentVariables: [
        {name: "POSTGRES_USER", value: "plausible"},
        {name: "POSTGRES_PASSWORD", value: $pgpw},
        {name: "POSTGRES_DB", value: "plausible"},
        {name: "PGDATA", value: "/var/lib/postgresql/data/pgdata"}
      ],
      volumeMounts: [{name: "pgdata", mountPath: "/var/lib/postgresql/data"}]
    },
    {
      name: "plausible",
      imageRegistryId: $ar, imageNamespace: $ns, imageName: $img, imageTag: $tag,
      environmentVariables: [
        {name: "DATABASE_URL", value: ("postgres://plausible:" + ($pgpw | @uri) + "@127.0.0.1:5432/plausible")},
        {name: "SECRET_KEY_BASE", value: $skb},
        {name: "PORT", value: "8000"},
        {name: "TRUST_CDN_COUNTRY_HEADER", value: "true"},
        {name: "SITES", value: $sites},
        {name: "ADMIN_API_KEY", value: $akey},
        {name: "BASE_URL", value: $base},
        {name: "MAXMIND_LICENSE_KEY", value: $mmkey},
        {name: "MAXMIND_EDITION", value: $mmed}
      ],
      endpoints: [{displayName: "web", cdn: {isSslEnabled: true, portMappings: [{containerPort: 8000}]}}]
    }
  ]
}')
created=$(api POST /apps "$body")
app_id=$(jq -r '.id' <<<"$created")
echo "Created app $app_id."
endpoints=$(api GET "/apps/$app_id/endpoints" || true)
echo "Endpoints:"
jq -c '[(.items // .)[]? | {displayName, publicHost: (.publicHost // .hostName // .url // null)}]' <<<"$endpoints" 2>/dev/null || echo "$endpoints"
