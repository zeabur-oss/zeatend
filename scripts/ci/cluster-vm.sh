#!/usr/bin/env bash
# Runs scripts/ci/cluster.sh in a new Ubuntu virtual machine, so that the cluster gets a clean host.
# Needs KVM and `nix develop .#vm`.
#
#   scripts/ci/cluster-vm.sh <k3s|rke2|kubesolo>
set -euo pipefail
cd "$(dirname "$0")/../.."
source scripts/lib.sh

distribution="${1:?usage: cluster-vm.sh <k3s|rke2|kubesolo>}"
image=https://cloud-images.ubuntu.com/releases/resolute/release-20261212/ubuntu-26.04-server-cloudimg-amd64.img
image_sha256=3deac6366b7ab3a2f0c60e96292362ec707ea245c8a5d3cbdff02f5afaa6f1c0
work="$(mktemp -d)"

done_step() { echo "[${SECONDS}s] $1"; }
on_exit() {
  local code=$?
  if ((code != 0)) && [[ -f "$work/console.log" ]]; then
    echo "::group::console of the virtual machine"
    tail -n 200 "$work/console.log"
    echo "::endgroup::"
  fi
  if [[ -f "$work/qemu.pid" ]]; then kill "$(cat "$work/qemu.pid")" || true; fi
  rm -rf "$work"
  exit "$code"
}
trap on_exit EXIT

curl -fsSL --retry 3 -o "$work/base.img" "$image" &
download=$!

cargo build --locked -p zeatend
cargo nextest archive --locked -p zeatend --archive-file "$work/tests.tar.zst"
done_step "built zeatend and the tests"

wait "$download"
echo "$image_sha256  $work/base.img" | sha256sum --check --quiet
done_step "downloaded the image"

ssh-keygen -q -t ed25519 -N '' -f "$work/key"
cat >"$work/user-data" <<CONFIG
#cloud-config
users:
  - name: ci
    shell: /bin/bash
    sudo: "ALL=(ALL) NOPASSWD:ALL"
    ssh_authorized_keys: ["$(cat "$work/key.pub")"]
CONFIG
# Its own name servers: the runner's can answer with an address that only the runner reaches.
cat >"$work/network" <<'CONFIG'
version: 2
ethernets:
  all:
    match: {name: "en*"}
    dhcp4: true
    dhcp4-overrides: {use-dns: false}
    nameservers: {addresses: [1.1.1.1, 8.8.8.8]}
CONFIG
echo "{instance-id: zeatend-ci, local-hostname: zeatend-ci}" >"$work/meta-data"
cloud-localds --network-config="$work/network" "$work/seed.img" "$work/user-data" "$work/meta-data"
qemu-img create -q -f qcow2 -b "$work/base.img" -F qcow2 "$work/disk.img" 40G
qemu-kvm -machine q35 -cpu host -smp "$(nproc)" -m 12G -display none \
  -drive "file=$work/disk.img,if=virtio,cache=unsafe,discard=unmap" \
  -drive "file=$work/seed.img,if=virtio,format=raw,readonly=on" \
  -nic user,model=virtio-net-pci,ipv6=off,hostfwd=tcp:127.0.0.1:2222-:22 \
  -serial "file:$work/console.log" -daemonize -pidfile "$work/qemu.pid"

vm() {
  ssh -q -i "$work/key" -p 2222 -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null \
    -o ConnectTimeout=5 -o ServerAliveInterval=15 ci@127.0.0.1 "$@"
}
for _ in $(seq 90); do
  if vm true; then break; fi
  sleep 1
done
vm cloud-init status --wait >/dev/null
done_step "started the virtual machine"

# The programs of the dev shell that the tests use, with what they need from the Nix store.
tools=(kubectl socat openssl cargo-nextest)
paths=()
path=""
for tool in "${tools[@]}"; do
  file="$(readlink -f "$(command -v "$tool")")"
  paths+=("$file")
  path+="$(dirname "$file"):"
done
mapfile -t libraries < <(ldd target/debug/zeatend | grep -oE '/nix/store/[^ ]+' | xargs -n1 readlink -f)
mapfile -t closure < <(nix-store --query --requisites "${paths[@]}" "${libraries[@]}" | sort -u)
tar -cf - "${closure[@]}" 2>/dev/null | vm sudo tar -xf - -C /
git archive HEAD | vm "mkdir zeatend && tar -xf - -C zeatend"
tar -cf - -C target/debug zeatend -C "$work" tests.tar.zst | vm "mkdir zeatend-bin && tar -xf - -C zeatend-bin"
done_step "copied the programs"

vm "cd zeatend && PATH=$path\$PATH ZEATEND_BIN=\$HOME/zeatend-bin/zeatend \
  ZEATEND_TESTS=\$HOME/zeatend-bin/tests.tar.zst scripts/ci/cluster.sh $distribution"
done_step "ran the cluster tests"
