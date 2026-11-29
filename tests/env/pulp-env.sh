#!/usr/bin/env bash
# Reproducible Pulp test environment (pulpcore + pulp_rpm + pulp_file all-in-one image).
#
#   tests/env/pulp-env.sh up   [pulp1|pulp2|pulp3]   start (reuses a running container)
#   tests/env/pulp-env.sh down [pulp1|pulp2|pulp3]   stop and remove container + volumes
#   tests/env/pulp-env.sh status
#   tests/env/pulp-env.sh pg-up | pg-down   PostgreSQL for the shared-database tests
#   tests/env/pulp-env.sh deb-signing-up [pulp1|pulp2]   Deb Release signing service (test GPG key)
#   tests/env/pulp-env.sh rpm-signing-up [pulp1|pulp2]   RPM metadata signing service (same key)
#   tests/env/pulp-env.sh container-signing-up [pulp1|pulp2]   container manifest signing service (same key; needs skopeo in the image)
#   tests/env/pulp-env.sh container-image   build localhost/pulp-tui-fixture:1 and :2 (one-file OCI images, for pulp_container tests)
#   tests/env/pulp-env.sh up-all | down-all  pulp1, pulp2, PostgreSQL and the fixture http server (down-all: pulp3 too)
#
# pulp1 (port 8080) is the main/downstream server. pulp2 (port 8081) is only
# needed by the replication tests (upstream). pulp3 (port 8082) has no CONTENT_ORIGIN, the
# default of pulpcore 3.95 and later, for the `origin` scenario only. All use admin/password.
# PostgreSQL (pg-up) listens on 127.0.0.1:55432, user and database pulp_tui,
# password $PG_PASSWORD (default pulp_tui_test, a test-only value).
set -euo pipefail

RUNTIME=${CONTAINER_RUNTIME:-podman}
IMAGE=${PULP_IMAGE:-quay.io/pulp/pulp:latest}
ENV_DIR=${PULP_ENV_DIR:-$(cd "$(dirname "$0")/../.." && pwd)/target/pulp-env}
ADMIN_PASSWORD=${PULP_ADMIN_PASSWORD:-password}
PG_IMAGE=${PG_IMAGE:-docker.io/library/postgres:16}
PG_PASSWORD=${PG_PASSWORD:-pulp_tui_test}
PG_NAME=pulp-tui-pg

port_of() { case "$1" in pulp1) echo 8080 ;; pulp2) echo 8081 ;; pulp3) echo 8082 ;; *) echo "unknown instance $1" >&2; exit 2 ;; esac; }

# `exec` in a Pulp container. In the latest image (CentOS Stream 10, rpm 4.19), the createrepo_c wheel loads its own
# older librpm, which cannot parse the system `%add_sysuser` macro: each pulpcore-manager run prints that one harmless
# line on stderr. It is dropped; all other stderr passes, line by line, before the function returns.
pulp_exec() {
  # stderr goes through the pipe and stdout around it (fd 3); pipefail keeps the exit code of exec.
  { $RUNTIME exec "$@" 2>&1 1>&3 3>&- | { grep --line-buffered -v '^error: Macro %add_sysuser has unterminated body$' || true; } >&2; } 3>&1
}

# The content origin must be reachable from the host (tests fetch served content)
# and, for the upstream, from the other container (replication downloads). pulp3 has none:
# its base_url is a path on the server.
origin_of() {
  case "$1" in
    pulp1) echo "http://127.0.0.1:$(port_of pulp1)" ;;
    pulp2) echo "http://host.containers.internal:$(port_of pulp2)" ;;
    *) echo "" ;;
  esac
}

wait_ready() {
  local port=$1 i
  for i in $(seq 1 120); do
    if curl -fsS -o /dev/null "http://127.0.0.1:$port/pulp/api/v3/status/"; then return 0; fi
    sleep 2
  done
  echo "Pulp on port $port did not become ready" >&2
  return 1
}

up() {
  local name=$1 port
  port=$(port_of "$name")
  if [ "$($RUNTIME inspect -f '{{.State.Running}}' "$name" 2>/dev/null || true)" = "true" ]; then
    echo "$name already running on port $port"
    return 0
  fi
  $RUNTIME rm -f "$name" >/dev/null 2>&1 || true
  mkdir -p "$ENV_DIR/$name"
  local origin content_origin=""
  origin=$(origin_of "$name")
  if [ -n "$origin" ]; then content_origin="CONTENT_ORIGIN = \"$origin\""; fi
  # Test-only key; recent images no longer generate one.
  cat >"$ENV_DIR/$name/settings.py" <<EOF
$content_origin
SECRET_KEY = "$(head -c 32 /dev/urandom | od -An -tx1 | tr -d ' \n')"
TOKEN_AUTH_DISABLED = True
# Exporters write here and importers read here (the pulp user owns the storage volume).
ALLOWED_EXPORT_PATHS = ["/var/lib/pulp/exports"]
ALLOWED_IMPORT_PATHS = ["/var/lib/pulp/exports"]
EOF
  local extra=()
  # Podman provides host.containers.internal; Docker on Linux needs an explicit mapping.
  [ "$(basename "$RUNTIME")" = docker ] && extra+=(--add-host=host.containers.internal:host-gateway)
  $RUNTIME run --detach --name "$name" --publish "$port:80" "${extra[@]}" \
    --volume "$ENV_DIR/$name:/etc/pulp:Z" \
    --volume "$name-storage:/var/lib/pulp" \
    --volume "$name-pgsql:/var/lib/pgsql" \
    --volume "$name-containers:/var/lib/containers" \
    "$IMAGE" >/dev/null
  wait_ready "$port"
  pulp_exec "$name" pulpcore-manager reset-admin-password --password "$ADMIN_PASSWORD" >/dev/null
  echo "$name ready: http://127.0.0.1:$port (admin/$ADMIN_PASSWORD)"
}

down() {
  local name=$1
  $RUNTIME rm -f "$name" >/dev/null 2>&1 || true
  $RUNTIME volume rm -f "$name-storage" "$name-pgsql" "$name-containers" >/dev/null 2>&1 || true
  echo "$name removed"
}

pg_up() {
  if [ "$($RUNTIME inspect -f '{{.State.Running}}' "$PG_NAME" 2>/dev/null || true)" = "true" ]; then
    echo "$PG_NAME already running on port 55432"
    return 0
  fi
  $RUNTIME rm -f "$PG_NAME" >/dev/null 2>&1 || true
  $RUNTIME run --detach --name "$PG_NAME" --publish 127.0.0.1:55432:5432 \
    --env POSTGRES_USER=pulp_tui --env POSTGRES_DB=pulp_tui --env POSTGRES_PASSWORD="$PG_PASSWORD" \
    --volume "$PG_NAME-data:/var/lib/postgresql/data" "$PG_IMAGE" >/dev/null
  # The first start runs a temporary server on the socket only; a TCP answer means the real one is up.
  local i
  for i in $(seq 1 60); do
    if $RUNTIME exec "$PG_NAME" pg_isready -q -h 127.0.0.1 -U pulp_tui -d pulp_tui; then
      echo "$PG_NAME ready: postgres://pulp_tui@127.0.0.1:55432/pulp_tui (password in \$PG_PASSWORD, default pulp_tui_test)"
      return 0
    fi
    sleep 1
  done
  echo "PostgreSQL did not become ready" >&2
  return 1
}

pg_down() {
  $RUNTIME rm -f "$PG_NAME" >/dev/null 2>&1 || true
  $RUNTIME volume rm -f "$PG_NAME-data" >/dev/null 2>&1 || true
  echo "$PG_NAME removed"
}

# Static HTTP server for the upstream fixture repositories (port 8000). Pulp containers
# reach it as http://host.containers.internal:8000/.
http_up() {
  local pidf="$ENV_DIR/http.pid"
  if [ -f "$pidf" ] && kill -0 "$(cat "$pidf")" 2>/dev/null; then echo "fixture http already running"; return 0; fi
  mkdir -p "$ENV_DIR"
  nohup python3 -m http.server 8000 --bind 0.0.0.0 --directory "$ENV_DIR/../fixtures/upstream" >"$ENV_DIR/http.log" 2>&1 &
  echo $! >"$pidf"
  echo "fixture http on :8000"
}
http_down() {
  local pidf="$ENV_DIR/http.pid"
  [ -f "$pidf" ] && kill "$(cat "$pidf")" 2>/dev/null || true
  rm -f "$pidf"
}

# Signing service for Debian Release files (deb live tests). The GPG key is test-only: it
# has no passphrase and exists only in the container's storage volume. Everything runs as
# the pulp user, so the workers can read the key ring and the script. Idempotent.
deb_signing_up() {
  local name=$1 port svc=pulp-tui-deb-test
  port=$(port_of "$name")
  if curl -fsS -u "admin:$ADMIN_PASSWORD" "http://127.0.0.1:$port/pulp/api/v3/signing-services/?name=$svc" | grep -q '"count":1'; then
    echo "$svc already registered on $name"
    return 0
  fi
  pulp_exec --interactive --user pulp "$name" bash -s -- /var/lib/pulp/pulp-tui-gpg "$svc" <<'EOS'
set -euo pipefail
home=$1 svc=$2
script=$home/sign-release.sh
mkdir -p "$home"
chmod 700 "$home"
export GNUPGHOME=$home
fpr() { gpg --batch --list-secret-keys --with-colons | awk -F: '/^fpr:/ {print $10; exit}'; }
[ -n "$(fpr)" ] || gpg --batch --pinentry-mode loopback --passphrase '' \
  --quick-generate-key 'pulp-tui test <pulp-tui@example.com>' rsa2048 sign never
# Adapted from DEB_SIGNING_SCRIPT_STRING of the pulp_deb functional tests: writes the
# inline and detached signatures of the Release file and prints their paths as JSON.
{
  echo '#!/bin/bash'
  echo "export GNUPGHOME=$home"
  echo "GPG_KEY_ID=$(fpr)"
  cat <<'EOF'
set -e
RELEASE_FILE="$(readlink -f "$1")"
DETACHED_SIGNATURE_PATH="${PULP_TEMP_WORKING_DIR}/Release.gpg"
INLINE_SIGNATURE_PATH="${PULP_TEMP_WORKING_DIR}/InRelease"
COMMON_GPG_OPTS="--batch --armor --digest-algo SHA256"
gpg ${COMMON_GPG_OPTS} --detach-sign --output "${DETACHED_SIGNATURE_PATH}" --local-user "${GPG_KEY_ID}" "${RELEASE_FILE}"
gpg ${COMMON_GPG_OPTS} --clearsign --output "${INLINE_SIGNATURE_PATH}" --local-user "${GPG_KEY_ID}" "${RELEASE_FILE}"
echo "{\"signatures\": {\"inline\": \"${INLINE_SIGNATURE_PATH}\", \"detached\": \"${DETACHED_SIGNATURE_PATH}\"}}"
EOF
} >"$script"
chmod 755 "$script"
pulpcore-manager add-signing-service "$svc" "$script" "$(fpr)" \
  --class deb:AptReleaseSigningService --gnupghome "$home"
EOS
  echo "$svc registered on $name"
}

# Signing service for RPM metadata (repomd.xml.asc), with the test GPG key of deb_signing_up
# (made here when missing). Idempotent.
rpm_signing_up() {
  local name=$1 port svc=pulp-tui-rpm-test
  port=$(port_of "$name")
  if curl -fsS -u "admin:$ADMIN_PASSWORD" "http://127.0.0.1:$port/pulp/api/v3/signing-services/?name=$svc" | grep -q '"count":1'; then
    echo "$svc already registered on $name"
    return 0
  fi
  pulp_exec --interactive --user pulp "$name" bash -s -- /var/lib/pulp/pulp-tui-gpg "$svc" <<'EOS'
set -euo pipefail
home=$1 svc=$2
script=$home/sign-metadata.sh
mkdir -p "$home"
chmod 700 "$home"
export GNUPGHOME=$home
fpr() { gpg --batch --list-secret-keys --with-colons | awk -F: '/^fpr:/ {print $10; exit}'; }
[ -n "$(fpr)" ] || gpg --batch --pinentry-mode loopback --passphrase '' \
  --quick-generate-key 'pulp-tui test <pulp-tui@example.com>' rsa2048 sign never
# Adapted from sign-metadata.sh of the pulp_rpm functional tests: writes the detached ASCII
# armored signature of the file and prints both paths as JSON.
{
  echo '#!/bin/bash'
  echo "export GNUPGHOME=$home"
  echo "GPG_KEY_ID=$(fpr)"
  cat <<'EOF'
set -e
gpg --batch --yes --armor --detach-sign --local-user "${GPG_KEY_ID}" --output "$1.asc" "$1"
echo "{\"file\": \"$1\", \"signature\": \"$1.asc\"}"
EOF
} >"$script"
chmod 755 "$script"
pulpcore-manager add-signing-service "$svc" "$script" "$(fpr)" \
  --class core:AsciiArmoredDetachedSigningService --gnupghome "$home"
EOS
  echo "$svc registered on $name"
}

# Signing service for container manifests (skopeo standalone-sign), with the test GPG key of deb_signing_up
# (made here when missing). Idempotent. Without skopeo in the container it warns and registers nothing (exit 0):
# the live sign test then skips.
container_signing_up() {
  local name=$1 port svc=pulp-tui-container-test
  port=$(port_of "$name")
  if curl -fsS -u "admin:$ADMIN_PASSWORD" "http://127.0.0.1:$port/pulp/api/v3/signing-services/?name=$svc" | grep -q '"count":1'; then
    echo "$svc already registered on $name"
    return 0
  fi
  pulp_exec --interactive --user pulp "$name" bash -s -- /var/lib/pulp/pulp-tui-gpg "$svc" <<'EOS'
set -euo pipefail
home=$1 svc=$2
if ! command -v skopeo >/dev/null; then
  echo "warning: skopeo is missing in this container: $svc not registered" >&2
  exit 0
fi
script=$home/sign-manifest.sh
mkdir -p "$home"
chmod 700 "$home"
export GNUPGHOME=$home
fpr() { gpg --batch --list-secret-keys --with-colons | awk -F: '/^fpr:/ {print $10; exit}'; }
[ -n "$(fpr)" ] || gpg --batch --pinentry-mode loopback --passphrase '' \
  --quick-generate-key 'pulp-tui test <pulp-tui@example.com>' rsa2048 sign never
# Pulp calls it with the manifest file as $1, and REFERENCE (the image) and SIG_PATH (the output) in the environment.
{
  echo '#!/bin/bash'
  echo "export GNUPGHOME=$home"
  echo "GPG_KEY_ID=$(fpr)"
  cat <<'EOF'
set -e
skopeo standalone-sign "$1" "$REFERENCE" "$GPG_KEY_ID" --output "$SIG_PATH"
echo "{\"signature_path\": \"$SIG_PATH\"}"
EOF
} >"$script"
chmod 755 "$script"
pulpcore-manager add-signing-service "$svc" "$script" "$(fpr)" \
  --class container:ManifestSigningService --gnupghome "$home"
EOS
  echo "$svc: done on $name"
}

# Two tiny one-file OCI images on the host (localhost/pulp-tui-fixture:1 and :2) for the pulp_container
# live tests: `podman push` sends them to Pulp. Idempotent: an existing image is kept.
container_image() {
  local n ctr rc
  for n in 1 2; do
    if $RUNTIME image exists "localhost/pulp-tui-fixture:$n"; then continue; fi
    mkdir -p "$ENV_DIR"
    echo "fixture $n" >"$ENV_DIR/fixture-$n.txt"
    ctr=$(buildah from scratch)
    # The working container is removed on every path (no trap: it would outlive the loop and the function).
    rc=0
    { buildah copy "$ctr" "$ENV_DIR/fixture-$n.txt" /fixture.txt >/dev/null &&
      buildah commit --quiet "$ctr" "localhost/pulp-tui-fixture:$n" >/dev/null; } || rc=$?
    buildah rm "$ctr" >/dev/null 2>&1 || true
    [ "$rc" -eq 0 ] || return "$rc"
    echo "built localhost/pulp-tui-fixture:$n"
  done
}

cmd=${1:-status}
shift || true
case "$cmd" in
  up) up "${1:-pulp1}" ;;
  down) down "${1:-pulp1}" ;;
  pg-up) pg_up ;;
  pg-down) pg_down ;;
  http-up) http_up ;;
  http-down) http_down ;;
  deb-signing-up) deb_signing_up "${1:-pulp1}" ;;
  rpm-signing-up) rpm_signing_up "${1:-pulp1}" ;;
  container-signing-up) container_signing_up "${1:-pulp1}" ;;
  container-image) container_image ;;
  up-all) up pulp1; up pulp2; pg_up; http_up ;;
  down-all) down pulp1; down pulp2; down pulp3; pg_down; http_down ;;
  status) $RUNTIME ps -a --filter name=pulp --format '{{.Names}} {{.Status}} {{.Ports}}' ;;
  *) echo "usage: $0 up|down|status [pulp1|pulp2|pulp3] | pg-up|pg-down | http-up|http-down | deb-signing-up|rpm-signing-up|container-signing-up [pulp1|pulp2] | container-image | up-all|down-all" >&2; exit 2 ;;
esac
