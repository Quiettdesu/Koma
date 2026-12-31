#!/usr/bin/env bash
# Uso: scripts/medir.sh [segundos]
# Mide Koma y su Suwayomi (Linux). Con varios Koma abiertos: KOMA_PID=<pid>.
# Arranque: KOMA_MEDIR=1 target/release/koma
S=${1:-60}
KOMA=${KOMA_PID:-$(pgrep -xo koma)} || { echo "Koma no está abierta"; exit 1; }
PIDS="$KOMA $(pgrep -P "$KOMA" java)"
cpu() { awk '{sub(/^.*\) /,""); print $12+$13}' "/proc/$1/stat"; }
declare -A A; for p in $PIDS; do A[$p]=$(cpu "$p"); done
sleep "$S"
for p in $PIDS; do
  ram=$(awk '/^Pss:/{print int($2/1024)}' "/proc/$p/smaps_rollup")
  swap=$(awk '/^SwapPss:/{print int($2/1024)}' "/proc/$p/smaps_rollup")
  use=$(( $(cpu "$p") - A[$p] ))
  pct=$(awk -v u="$use" -v h="$(getconf CLK_TCK)" -v s="$S" 'BEGIN{printf "%.1f", 100*u/h/s}')
  gpu=$(cat /proc/$p/fdinfo/* 2>/dev/null | awk '/^drm-client-id/{id=$2} /^drm-(resident|memory)-/{m[id" "$1]=$2} END{for(i in m)t+=m[i]; print int(t/1024)}')
  echo "$(cat /proc/$p/comm): RAM ${ram} MiB (+ ${swap} en swap), CPU ${pct} %, GPU ${gpu} MiB, hilos $(ls /proc/$p/task | wc -l)"
done
