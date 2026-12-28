#!/usr/bin/env bash
# Installs a cluster on this host with zeatend, as a person would, runs the cluster tests on it,
# applies again and uninstalls. It changes the host: run it on a disposable machine only.
#
#   scripts/ci/cluster.sh <k3s|rke2|kubesolo>
set -euo pipefail
cd "$(dirname "$0")/../.."
source scripts/lib.sh

distribution="${1:?usage: cluster.sh <k3s|rke2|kubesolo>}"
case "$distribution" in
  k3s) admin=/etc/rancher/k3s/k3s.yaml ;;
  rke2) admin=/etc/rancher/rke2/rke2.yaml ;;
  kubesolo) admin=/var/lib/kubesolo/pki/admin/admin.kubeconfig ;;
  *) echo "unknown distribution $distribution" >&2; exit 2 ;;
esac
unit="$distribution"
[[ "$distribution" == rke2 ]] && unit=rke2-server
step="prepare the runner"

# On failure, print what the cluster was doing, so the log explains it without a rerun.
dump() {
  echo "::group::listening programs"
  sudo ss -ltnp || true
  echo "::endgroup::"
  echo "::group::$unit journal"
  sudo journalctl -u "$unit" --no-pager -o short-precise | tail -n 2000 || true
  echo "::endgroup::"
  if sudo test -f "$admin"; then
    echo "::group::pods, deployments and events"
    sudo "$(command -v kubectl)" --kubeconfig "$admin" --request-timeout=10s get nodes,pods,deployments -A -o wide || true
    sudo "$(command -v kubectl)" --kubeconfig "$admin" --request-timeout=10s get events -A --sort-by=.lastTimestamp || true
    echo "::endgroup::"
  fi
}
on_exit() {
  local code=$?
  if [[ -n "${PROXY_PID:-}" ]]; then kill "$PROXY_PID" || true; fi
  if ((code != 0)); then
    echo "::error::$distribution: $step failed (exit $code)" >&2
    dump
  fi
  exit "$code"
}
trap on_exit EXIT

step="build zeatend and prepare the JWT issuer"
cargo build --locked -p zeatend
zeatend="$PWD/target/debug/zeatend"
work="$(mktemp -d)"
config="$work/config.yaml"

# A test JWT issuer: crates/zeatend/tests/kubernetes.rs serves it on 127.0.0.1:8943 with this
# certificate, and the API server trusts it through apiServer.authenticationConfig.
issuer="$(mktemp -d)"
openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -days 1 \
  -subj /CN=zeatend-test-issuer-ca -keyout "$issuer/ca.key" -out "$issuer/ca.pem" 2>/dev/null
openssl req -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -subj /CN=127.0.0.1 \
  -keyout "$issuer/server.key" -out "$issuer/server.csr" 2>/dev/null
openssl x509 -req -in "$issuer/server.csr" -CA "$issuer/ca.pem" -CAkey "$issuer/ca.key" \
  -CAcreateserial -days 1 -out "$issuer/server.pem" \
  -extfile <(printf 'subjectAltName=IP:127.0.0.1\nextendedKeyUsage=serverAuth\n') 2>/dev/null
openssl x509 -in "$issuer/server.pem" -outform DER -out "$issuer/server.der"
openssl pkcs8 -topk8 -nocrypt -in "$issuer/server.key" -outform DER -out "$issuer/server.key.der"
export ZEATEND_TEST_ISSUER_DIR="$issuer" ZEATEND_TEST_DISTRIBUTION="$distribution"

# Writes the configuration with the issuer for the audiences in $1, such as `[kubernetes]`.
write_config() {
  {
    echo "distribution: $distribution"
    echo "apiServer:"
    echo "  authenticationConfig:"
    echo "    apiVersion: apiserver.config.k8s.io/v1"
    echo "    kind: AuthenticationConfiguration"
    echo "    jwt:"
    echo "      - issuer:"
    echo "          url: https://127.0.0.1:8943"
    echo "          audiences: $1"
    echo "          certificateAuthority: |"
    sed 's/^/            /' "$issuer/ca.pem"
    echo "        claimMappings:"
    echo "          username: {claim: sub, prefix: \"zeabur:\"}"
    echo "          groups: {claim: groups, prefix: \"zeabur:\"}"
  } >"$config"
}
jwt_test() {
  ZEATEND_TEST_AUDIENCE="$1" cargo nextest run --locked --run-ignored only \
    -E 'binary(kubernetes) and test(trusted_issuer)'
}
write_config "[kubernetes]"

step="plan the install"
sudo "$zeatend" --config "$config" plan

if [[ "$distribution" == k3s ]]; then
  # Hold the download open while the transient unit still exists.
  step="wait for the install unit to contact the local proxy"
  coproc PROXY { exec socat TCP4-LISTEN:18444,bind=127.0.0.1,reuseaddr STDIO; }
  password=ci-only-proxy-password
  HTTPS_PROXY="http://ci:$password@127.0.0.1:18444" sudo --preserve-env=HTTPS_PROXY \
    "$zeatend" --no-telemetry --config "$work/default-k3s.yaml" apply >/dev/null 2>&1 &
  client=$!
  read -r -t 45 request <&"${PROXY[0]}"
  [[ "$request" == 'CONNECT '* ]]

  step="check the install unit properties for the proxy password"
  properties="$(sudo systemctl show --all 'zeatend-install-*.service')"
  pid="$(sudo systemctl show -p MainPID --value 'zeatend-install-*.service')"
  [[ "$pid" =~ ^[1-9][0-9]*$ && -n "$properties" && "$properties" != *"$password"* ]]
  step="check the install process arguments for the proxy password"
  args="$(sudo cat "/proc/$pid/cmdline" | tr '\0' ' ')"
  [[ "$args" == *'apply --foreground'* && "$args" != *"$password"* ]]
  kill "$PROXY_PID"
  step="check the failed download through the closed proxy"
  status=0
  wait "$client" || status=$?
  # The proxy closed the connection. The download must have failed as unreachable.
  [[ "$status" == 3 ]]
fi

if [[ "$distribution" == rke2 ]]; then
  step="interrupt the RKE2 install before the first start"
  state=/var/lib/rancher/zeatend
  service=/usr/local/lib/systemd/system/rke2-server.service
  block=/run/systemd/system/rke2-server.service.d/ci-stop.conf
  sudo mkdir -p "$(dirname "$block")"
  printf '[Unit]\nRefuseManualStart=yes\n' | sudo tee "$block" >/dev/null
  status=0
  sudo "$zeatend" --config "$config" apply --foreground 2>&1 | tee "$work/install.log" || status=$?
  sudo rm "$block"
  [[ "$status" == 2 ]]
  grep -Fq "error: systemctl enable --now $unit" "$work/install.log"
  sudo test -x /usr/local/bin/rke2
  sudo test -f "$state/restart-owed"
  sudo test ! -e "$state/record.json"
  # Leave the binary but no unit, as after a partial extraction.
  sudo mv "$service" "$work/rke2-server.service"
  sudo systemctl daemon-reload
fi

step="finish the install"
sudo "$zeatend" --config "$config" apply --foreground
if [[ "$distribution" == rke2 ]]; then
  step="check the restored RKE2 unit and install record"
  sudo cmp "$work/rke2-server.service" "$service"
  sudo test -s "$state/record.json"
  sudo test ! -e "$state/restart-owed"
fi

step="check the node and run doctor"
kubeconfig="$(mktemp)"
sudo install -m 0600 -o "$(id -u)" "$admin" "$kubeconfig"
export KUBECONFIG="$kubeconfig"
kubectl get nodes -o wide
# Exit 1 is a warning, such as a runner's small disk; 2 and 3 fail.
status=0
sudo "$zeatend" --config "$config" doctor || status=$?
((status <= 1)) || { echo "zeatend doctor exited $status" >&2; exit 1; }
if [[ "$distribution" == kubesolo ]]; then
  # A node selector that KubeSolo adds to a Job keeps helm-controller from installing any chart.
  # The first start creates KubeSolo's webhook, and each later one writes its rules again.
  step="check that KubeSolo leaves Jobs as they are"
  for start in first later; do
    if [[ "$start" == later ]]; then sudo systemctl restart "$unit"; fi
    selector="$(kubectl create job probe --image=probe --dry-run=server -o jsonpath='{.spec.template.spec.nodeSelector}')"
    [[ -z "$selector" ]] || { echo "after the $start start: $selector" >&2; exit 1; }
  done
fi
# KubeSolo enforces no NetworkPolicy (crates/zeatend-plan/src/kubesolo.rs), so it has no
# isolation to test.
if [[ "$distribution" != kubesolo ]]; then
  step="test network policies"
  cargo nextest run --locked --run-ignored only -E 'binary(kubernetes) and not test(trusted_issuer)'
fi
step="test the JWT issuer"
jwt_test kubernetes

# Repair a running unit left disabled by an earlier upgrade without restarting it.
step="enable the running unit without restarting it"
sudo systemctl is-enabled --quiet "$unit"
before="$(systemctl show -p InvocationID --value "$unit")"
sudo systemctl disable "$unit"
sudo "$zeatend" --config "$config" apply --foreground
sudo systemctl is-enabled --quiet "$unit"
[[ -n "$before" && "$(systemctl show -p InvocationID --value "$unit")" == "$before" ]]

# A missing K3s unit runs the same installer as an upgrade while K3s is active.
if [[ "$distribution" == k3s ]]; then
  step="plan the missing K3s unit repair"
  echo 'MANAGED_SENTINEL=installer-value' | sudo tee -a /etc/systemd/system/k3s.service.env >/dev/null
  sudo install -m 0600 /dev/null /etc/rancher/k3s/snapshots.env
  echo 'OPERATOR_SENTINEL=operator-value' | sudo tee /etc/rancher/k3s/snapshots.env >/dev/null
  sudo mkdir -p /etc/systemd/system/k3s.service.d
  printf '[Service]\nEnvironmentFile=/etc/rancher/k3s/snapshots.env\n' |
    sudo tee /etc/systemd/system/k3s.service.d/90-snapshots.conf >/dev/null
  sudo mv /etc/systemd/system/k3s.service "$work/k3s.service"
  plan="$(sudo "$zeatend" --config "$config" plan --output json)"
  [[ "$plan" == *service.environmentReplaced* && "$plan" != *installer-value* && "$plan" != *operator-value* ]]
fi

# A changed issuer list is written again: the issuer's tokens are now for another audience.
step="apply the new JWT audience"
write_config "[zeatend-test]"
sudo "$zeatend" --config "$config" plan
sudo "$zeatend" --config "$config" apply --foreground
sudo systemctl is-enabled --quiet "$unit"
if [[ "$distribution" == k3s ]]; then
  pid="$(systemctl show -p MainPID --value k3s)"
  sudo grep -zqx 'OPERATOR_SENTINEL=operator-value' "/proc/$pid/environ"
fi
step="test the new JWT audience"
jwt_test zeatend-test

if [[ "$distribution" == k3s ]]; then
  step="interrupt uninstall after the K3s volumes move"
  storage=/var/lib/rancher/k3s/storage
  stash=/var/lib/rancher/.zeatend-kept-k3s-storage
  uninstall=/usr/local/bin/k3s-uninstall.sh
  sudo mkdir -p "$storage"
  echo "keep this volume" >"$work/data"
  sudo cp "$work/data" "$storage/ci-data"
  # Zeatend runs this script immediately after moving the volumes.
  sudo chmod a-x "$uninstall"
  status=0
  sudo "$zeatend" --config "$config" uninstall --yes 2>&1 | tee "$work/uninstall.log" || status=$?
  sudo chmod +x "$uninstall"
  [[ "$status" == 2 ]]
  grep -Fq "error: $uninstall" "$work/uninstall.log"
  sudo cmp "$work/data" "$stash/ci-data"
  sudo test ! -e "$storage"

  step="resume uninstall and check the restored K3s volumes"
  sudo "$zeatend" --config "$config" uninstall --yes
  sudo test ! -e "$uninstall"
  sudo cmp "$work/data" "$storage/ci-data"
  sudo test ! -e "$stash"
fi
step="uninstall and delete volumes"
sudo "$zeatend" --config "$config" uninstall --yes --delete-volumes
if [[ "$distribution" == k3s ]]; then
  sudo test ! -e "$storage"
fi
if sudo systemctl is-active --quiet "$distribution" "$distribution-server" 2>/dev/null; then
  echo "$distribution still runs after uninstall" >&2
  exit 1
fi
