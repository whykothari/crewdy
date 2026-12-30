#!/usr/bin/env bash
# Downloads the speech models. Usage: ./scripts/fetch-models.sh [folder [file to get again]]
set -euo pipefail

base=https://github.com/k2-fsa/sherpa-onnx/releases/download
if [ "$(uname)" = Darwin ]; then
  dir="$HOME/Library/Application Support/Crewdy/models"
else
  dir="${XDG_DATA_HOME:-$HOME/.local/share}/crewdy/models"
fi
dir="${1:-$dir}"
again="${2:-}"
mkdir -p "$dir"
cd "$dir"

# A download that stops must not look like an installed model, so each one moves to its place when it is complete.
new=$(mktemp -d "$PWD/.new.XXXXXX")
trap 'rm -rf "$new"' EXIT

sum() {
  if command -v sha256sum >/dev/null; then sha256sum; else shasum -a 256; fi | cut -d ' ' -f 1
}

# download <address> <file> <SHA-256>. The files on the server can change, so Crewdy takes only the ones that it was tested with.
download() {
  curl -fsSL "$base/$1/$2" -o "$new/$2"
  if [ "$(sum < "$new/$2")" != "$3" ]; then
    echo "$2 is not the file that Crewdy was tested with, so it was not installed. Get a newer Crewdy." >&2
    exit 1
  fi
}

speech=sherpa-onnx-streaming-zipformer-en-2023-06-26
if [ ! -d "$speech" ]; then
  download asr-models "$speech.tar.bz2" 639e25b578e9e997131402199419c13a941f8e4e198e2da1ce57dbf5cf401282
  tar xjf "$new/$speech.tar.bz2" -C "$new"
  mv "$new/$speech" .
fi

one_file() {
  [ -f "$2" ] && [ "$2" != "$again" ] && return
  download "$1" "$2" "$3"
  mv "$new/$2" .
}
one_file asr-models silero_vad.onnx 9e2449e1087496d8d4caba907f23e0bd3f78d91fa552479bb9c23ac09cbb1fd6
one_file speaker-recongition-models 3dspeaker_speech_campplus_sv_en_voxceleb_16k.onnx 98daf9bcf1c8abf3db374fec4c27a5eda7c58705bb3f180d057b085a72a88bb5
