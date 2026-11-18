#!/usr/bin/env bash
set -euo pipefail

base=https://github.com/k2-fsa/sherpa-onnx/releases/download
if [ "$(uname)" = Darwin ]; then
  dir="$HOME/Library/Application Support/Crewdy/models"
else
  dir="${XDG_DATA_HOME:-$HOME/.local/share}/crewdy/models"
fi
mkdir -p "$dir"
cd "$dir"

speech=sherpa-onnx-streaming-zipformer-en-2023-06-26
[ -d "$speech" ] || curl -fsSL "$base/asr-models/$speech.tar.bz2" | tar xj

vad=silero_vad.onnx
[ -f "$vad" ] || curl -fsSLO "$base/asr-models/$vad"

voice=3dspeaker_speech_campplus_sv_en_voxceleb_16k.onnx
[ -f "$voice" ] || curl -fsSLO "$base/speaker-recongition-models/$voice"
