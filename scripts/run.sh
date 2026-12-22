#!/usr/bin/env bash
set -eu

kernel="$1"

# Match beigecore's RV64IMAC core and its Bare address space.
cpu=rv64,h=false,f=false,d=false,zfa=false,zfh=false,zfhmin=false
cpu+=,mmu=false,pmp=false,sstc=false,svadu=false,zihpm=false,debug=false
cpu+=,zba=false,zbb=false,zbc=false,zbs=false,zawrs=false
cpu+=,zicbom=false,zicboz=false,zihintntl=false,zihintpause=false

exec qemu-system-riscv64 \
  -cpu "$cpu" -smp 1 -m 8M \
  -machine virt \
  -bios target/opensbi-rv64imac/platform/generic/firmware/fw_dynamic.bin \
  -nographic \
  -serial mon:stdio \
  -kernel "$kernel"
