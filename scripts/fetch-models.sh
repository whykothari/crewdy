#!/usr/bin/env bash
# Downloads the speech models. Usage: ./scripts/fetch-models.sh [folder]
set -euo pipefail

base=https://github.com/k2-fsa/sherpa-onnx/releases/download
if [ "$(uname)" = Darwin ]; then
  dir="$HOME/Library/Application Support/Crewdy/models"
else
  dir="${XDG_DATA_HOME:-$HOME/.local/share}/crewdy/models"
fi
dir="${1:-$dir}"
mkdir -p "$dir"
cd "$dir"

# A download that stops must not look like an installed model, so each one moves to its place when it is complete.
new=$(mktemp -d "$PWD/.new.XXXXXX")
trap 'rm -rf "$new"' EXIT

speech=sherpa-onnx-streaming-zipformer-en-2023-06-26
if [ ! -d "$speech" ]; then
  curl -fsSL "$base/asr-models/$speech.tar.bz2" -o "$new/$speech.tar.bz2"
  tar xjf "$new/$speech.tar.bz2" -C "$new"
  mv "$new/$speech" .
fi

one_file() {
  [ -f "$2" ] && return
  curl -fsSL "$base/$1/$2" -o "$new/$2"
  mv "$new/$2" .
}
one_file asr-models silero_vad.onnx
one_file speaker-recongition-models 3dspeaker_speech_campplus_sv_en_voxceleb_16k.onnx
