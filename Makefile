# La Familia: the commands that people and the CI run. `make help` lists them.
#
# What differs from machine to machine (where the Android SDK is, which phone
# to install on, the dev server's addresses) comes from the environment or
# from an untracked `local.env`; see `local.env.example`.
-include local.env
export

CARGO ?= cargo
ADB ?= adb
COMPOSE_DEV := docker compose --project-name lafamilia-dev --file deploy/compose.dev.yml

DEV_SERVER_PORT ?= 8787
DEV_DEX_PORT ?= 5556

HOST_LIB := target/debug/liblafamilia_ffi.$(if $(filter Darwin,$(shell uname -s)),dylib,so)
BINDINGS := android/bridge/src/generated/kotlin
JNI_LIBS := android/bridge/src/main/jniLibs
APK := android/app/build/outputs/apk/debug/app-debug.apk

.DEFAULT_GOAL := help
.PHONY: help test bindings android-libs android android-test install dev dev-logs dev-down reverse smoke seed shots

help: ## List the commands
	@grep -hE '^[a-z-]+:.*## ' $(MAKEFILE_LIST) | awk -F ':.*## ' '{ printf "  %-14s %s\n", $$1, $$2 }'

test: ## Everything that must pass before a change lands: format, lints, all Rust tests
	$(CARGO) fmt --all --check
	$(CARGO) clippy --workspace --all-targets -- -D warnings
	@# On its own the core is built without the bindings, where it forbids unsafe code.
	$(CARGO) clippy -p lafamilia-core --all-targets -- -D warnings
	$(CARGO) test --workspace

bindings: ## Write what Android takes from Rust: the Kotlin bindings, the texts and the colours
	$(CARGO) run --quiet -p xtask -- i18n
	$(CARGO) run --quiet -p xtask -- design
	$(CARGO) build -p lafamilia-ffi --features bindgen
	rm -rf $(BINDINGS)
	target/debug/uniffi-bindgen generate $(HOST_LIB) --language kotlin --no-format --out-dir $(BINDINGS)

android-libs: ## Build the core for phones (arm64) and emulators (x86_64); needs ANDROID_NDK_HOME
	$(CARGO) ndk --target arm64-v8a --target x86_64 --platform 28 --output-dir $(JNI_LIBS) build -p lafamilia-ffi --release

android: bindings android-libs ## Build the debug app
	cd android && ./gradlew --console=plain :app:assembleDebug

android-test: bindings ## Test the bindings on this machine's JVM
	cd android && ./gradlew --console=plain :bridge:testDebugUnitTest

shots: bindings ## Draw every screen with the demo family into android/app/build/shots; ONLY=part of a name
	cd android && ./gradlew --console=plain :app:testDebugUnitTest --rerun -Pshots=$(ONLY)

install: android ## Build the debug app and install it on the phone that ANDROID_SERIAL names
	$(ADB) install -r $(APK)

dev: ## Start a server for development with a test identity provider (Dex)
	$(COMPOSE_DEV) up --build --detach --wait
	@$(COMPOSE_DEV) logs server 2>&1 | grep -F '/setup?token=' | tail -n 1 || true

dev-logs: ## Follow the development server's log
	$(COMPOSE_DEV) logs --follow

dev-down: ## Stop the development server; its data stays
	$(COMPOSE_DEV) down

reverse: ## Let the phone reach the development server and Dex on its own loopback (adb reverse)
	$(ADB) reverse tcp:$(DEV_SERVER_PORT) tcp:$(DEV_SERVER_PORT)
	$(ADB) reverse tcp:$(DEV_DEX_PORT) tcp:$(DEV_DEX_PORT)

smoke: ## Sign in through Dex against the running development server
	scripts/smoke.sh

seed: ## Fill the development server with a family and a pin board to look at
	scripts/seed.sh
