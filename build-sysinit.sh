#!/bin/bash
set -e
export PATH=$HOME/.cargo/bin:$PATH
NDK=/home/user/vm/skyward-build/android-ndk-r29
TC=$NDK/toolchains/llvm/prebuilt/linux-x86_64
export CC_aarch64_linux_android=$TC/bin/aarch64-linux-android30-clang
export AR_aarch64_linux_android=$TC/bin/llvm-ar
export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER=$TC/bin/aarch64-linux-android30-clang
cd /home/user/vm/skyward-build/skyward-0.6.1
exec cargo build --release --locked -p skyward-system-init --target aarch64-linux-android
