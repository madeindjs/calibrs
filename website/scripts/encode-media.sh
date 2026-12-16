#!/usr/bin/env bash
# Encodes the screen recordings in ../screenshots into web formats under public/media:
# a VP9 WebM (main source), an H.264 MP4 (fallback for older Safari) and a WebP poster.
# The .mov sources are not committed; the outputs are. Needs ffmpeg and cwebp.
set -euo pipefail

here="$(cd "$(dirname "$0")/.." && pwd)"
src="${1:-$here/../screenshots}"
out="$here/public/media"
mkdir -p "$out"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

for mov in "$src"/*.mov; do
  name="$(basename "$mov" .mov)"
  echo "==> $name"
  filters="fps=30,scale=1266:-2:flags=lanczos,format=yuv420p"

  ffmpeg -hide_banner -loglevel error -y -i "$mov" -an -vf "$filters" \
    -c:v libvpx-vp9 -crf 42 -b:v 0 -row-mt 1 -deadline good -cpu-used 2 \
    -pass 1 -passlogfile "$tmp/$name" -f webm /dev/null
  ffmpeg -hide_banner -loglevel error -y -i "$mov" -an -vf "$filters" \
    -c:v libvpx-vp9 -crf 42 -b:v 0 -row-mt 1 -deadline good -cpu-used 2 \
    -pass 2 -passlogfile "$tmp/$name" "$out/$name.webm"

  ffmpeg -hide_banner -loglevel error -y -i "$mov" -an -vf "$filters" \
    -c:v libx264 -preset slow -crf 28 -profile:v high -movflags +faststart "$out/$name.mp4"

  ffmpeg -hide_banner -loglevel error -y -i "$mov" -vf "scale=1266:-2:flags=lanczos" \
    -frames:v 1 "$tmp/$name.png"
  cwebp -quiet -q 80 "$tmp/$name.png" -o "$out/$name-poster.webp"
done

ls -lh "$out"
