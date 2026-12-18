#!/usr/bin/env bash
# Builds web, Android app and server, then puts them live on this PC.
# Run from an elevated Git Bash: tools/release.sh (or see "step" below)
set -euo pipefail
cd "$(dirname "$0")/.."
export PATH="$HOME/.cargo/bin:$PATH"
# The JAVA_HOME of this PC contains quote characters, which Gradle rejects.
TRUNK=/e/Tools/trunk/trunk.exe
export JAVA_HOME=E:/Tools/jdk-21.0.12.1+1 ANDROID_HOME=E:/Tools/android-sdk
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)

# Gradle cannot run under Windows sudo, so build first without it and then
# install elevated: tools/release.sh build && sudo ... tools/release.sh install
step=${1:-all}
if [ "$step" != install ]; then
  (cd crates/web && "$TRUNK" build --release)
  (cd android && ./gradlew --console=plain -q assembleRelease)
  cargo build --release -p moto-server
fi
[ "$step" = build ] && exit 0

mkdir -p live
rm -rf live/web.new
cp -r dist live/web.new
cp android/app/build/outputs/apk/release/app-release.apk live/web.new/mototrack.apk
echo "{\"version\":\"$version\"}" > live/web.new/app.json
nssm stop MotoTrackAPI || true
rm -rf live/web.old
[ -d live/web ] && mv live/web live/web.old
mv live/web.new live/web
cp target/release/moto-server.exe live/
# NSSM reports an error while the service is still starting.
nssm start MotoTrackAPI || true
curl -fsS --retry 10 --retry-delay 2 --retry-connrefused http://127.0.0.1:4000/api/health && echo " MotoTrack $version live"
