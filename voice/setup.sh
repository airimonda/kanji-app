#!/bin/sh
# Sets up Kokoro, the voice, for this app only. Downloads about 700 MB (most of
# it PyTorch and the 330 MB model) and needs `brew install uv`. Runs offline after that.
set -e
cd "$(dirname "$0")"
folder="$HOME/Library/Application Support/kanji-app/voice"
mkdir -p "$folder"
[ -x "$folder/venv/bin/python" ] || uv venv --python 3.12 "$folder/venv"
uv pip install --python "$folder/venv/bin/python" -r requirements.txt
"$folder/venv/bin/python" speak.py --online
echo "Next: kanji voice"
