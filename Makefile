PROJECT := vertos
TARGET := riscv64imac-unknown-none-elf
PROFILE ?= release

KERNEL := target/$(TARGET)/$(PROFILE)/$(PROJECT)
KERNEL_BIN := $(KERNEL).bin
LINKER_SCRIPT := linker/kernel.ld

USER_ELF := target/$(TARGET)/release/shell
USER_BIN := target/$(TARGET)/release/shell.bin
USER_LINKER_SCRIPT := user/linker/user.ld
USER_RUSTFLAGS := -C link-arg=-T$(USER_LINKER_SCRIPT) -C relocation-model=static
OBJCOPY ?= llvm-objcopy

KERNEL_SOURCES := Makefile .cargo/config.toml Cargo.toml Cargo.lock rust-toolchain.toml $(LINKER_SCRIPT) \
	$(shell find src -type f -name '*.rs') $(wildcard boot/*.S)
USER_SOURCES := Makefile .cargo/config.toml rust-toolchain.toml Cargo.toml Cargo.lock user/Cargo.toml $(USER_LINKER_SCRIPT) \
	$(shell find user/src -type f -name '*.rs') $(wildcard user/boot/*.S)

.DEFAULT_GOAL := help

.PHONY: help fmt check build user opensbi run test test-shell clean

help: ## Show help
	@awk 'BEGIN {FS = ":.*?## "}; /^[a-zA-Z0-9_-]+:.*?## / {printf "\033[36m%-10s\033[0m %s\n", $$1, $$2}' $(MAKEFILE_LIST)

fmt: ## Format Rust sources
	cargo fmt --all

check: $(USER_BIN) ## Check the kernel without building
	+cargo check --target $(TARGET)

$(USER_ELF): $(USER_SOURCES)
	+RUSTFLAGS="$(USER_RUSTFLAGS)" cargo build -p shell --target $(TARGET) --release

$(USER_BIN): $(USER_ELF)
	$(OBJCOPY) -O binary $< $@

user: $(USER_BIN) ## Build the embedded U-mode program

$(KERNEL): $(KERNEL_SOURCES) $(USER_BIN)
	+cargo build --target $(TARGET) --$(PROFILE)

$(KERNEL_BIN): $(KERNEL)
	$(OBJCOPY) -O binary $< $@

build: $(KERNEL_BIN) ## Build the kernel and its raw binary

opensbi: ## Build OpenSBI firmware for QEMU virt
	@test -f third_party/opensbi/Makefile || { echo "Run git submodule update --init --recursive" >&2; exit 1; }
	@mkdir -p target
	$(MAKE) -C third_party/opensbi O="$(CURDIR)/target/opensbi-rv64imac" PLATFORM=generic \
		LLVM=-22 CC="$(CURDIR)/tools/opensbi-clang" PLATFORM_RISCV_XLEN=64 \
		PLATFORM_RISCV_ISA=rv64imac_zicsr_zifencei PLATFORM_RISCV_ABI=lp64 \
		FW_PAYLOAD=n FW_JUMP=n

run: build opensbi ## Run the kernel with QEMU
	./scripts/run.sh $(KERNEL)

test: $(USER_BIN) opensbi ## Run kernel tests with QEMU
	+cargo test --target $(TARGET) --lib

test-shell: build opensbi ## Exercise the U-mode shell with scripted QEMU input
	python3 scripts/test_shell.py $(KERNEL)

.PHONY: addr2line
addr2line: ## Resolve an address to source lines (specify ADDR=0x...)
	riscv64-unknown-elf-addr2line -i -e $(KERNEL) $(ADDR)

clean: ## Remove build artifacts
	cargo clean
