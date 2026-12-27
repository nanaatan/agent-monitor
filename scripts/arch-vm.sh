#!/usr/bin/env bash
# Throwaway Arch VM for the clean-room install test. Everything lives in data/arch-vm (git-ignored); delete it to start over.
# Usage: arch-vm fetch | disk [SIZE] | install | run | clean
set -euo pipefail
cd "$(dirname "$0")/.."
V=data/arch-vm
DATE=${ARCH_ISO_DATE:-2026.12.01}
BASE=https://archive.archlinux.org/iso/$DATE
NAME=archlinux-$DATE-x86_64.iso
# ssh from this laptop: ssh -p 2222 root@127.0.0.1
NET=(-nic user,hostfwd=tcp:127.0.0.1:2222-:22)
COMMON=(-m 2G -smp 2 -nographic)
# ARCH_VM_PIPE=1: console on the fifos data/arch-vm/console.in and console.out (for an agent), not on this terminal
if [ -n "${ARCH_VM_PIPE:-}" ]; then
  mkdir -p "$V"
  for f in console.in console.out; do [ -p "$V/$f" ] || mkfifo "$V/$f"; done
  COMMON=(-m 2G -smp 2 -display none -monitor none -serial "pipe:$V/console")
fi
[ -w /dev/kvm ] && COMMON+=(-enable-kvm -cpu host)

case "${1:-}" in
fetch) # the only download: the pinned ISO and its checksum list from the Arch archive
  mkdir -p "$V"
  curl -fL --progress-bar -o "$V/sha256sums.txt" "$BASE/sha256sums.txt"
  [ -f "$V/$NAME" ] || curl -fL -C - --progress-bar -o "$V/$NAME" "$BASE/$NAME"
  (cd "$V" && grep " $NAME\$" sha256sums.txt | sha256sum -c -)
  ls -l "$V/$NAME"
  ;;
disk) # empty disk for the manual install
  qemu-img create -f qcow2 "$V/disk.qcow2" "${2:-8G}"
  ;;
install) # live ISO on this terminal (serial console); the kernel is taken out of the ISO so no window opens
  mkdir -p "$V/boot"
  bsdtar -xf "$V/$NAME" -C "$V/boot" arch/boot/x86_64/vmlinuz-linux arch/boot/x86_64/initramfs-linux.img
  exec qemu-system-x86_64 "${COMMON[@]}" "${NET[@]}" \
    -kernel "$V/boot/arch/boot/x86_64/vmlinuz-linux" -initrd "$V/boot/arch/boot/x86_64/initramfs-linux.img" \
    -append "archisobasedir=arch archisodevice=/dev/sr0 console=ttyS0" \
    -drive "file=$V/$NAME,media=cdrom,readonly=on" -drive "file=$V/disk.qcow2,if=virtio"
  ;;
run) # the installed system
  exec qemu-system-x86_64 "${COMMON[@]}" "${NET[@]}" -drive "file=$V/disk.qcow2,if=virtio"
  ;;
clean)
  rm -rf -- "$V"
  ;;
*)
  echo "usage: arch-vm fetch | disk [SIZE] | install | run | clean" >&2
  exit 2
  ;;
esac
