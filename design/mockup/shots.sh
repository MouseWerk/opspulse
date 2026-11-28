#!/bin/bash
# Screenshots der Mockups mit Headless-Chromium. Aufruf: shots.sh [name ...]
M="$(cd "$(dirname "$0")" && pwd)"; O="$M/screens"
shot(){ # name file query width height
  chromium --headless --no-sandbox --disable-gpu --hide-scrollbars --force-device-scale-factor=1 --virtual-time-budget=2500 \
    --window-size=$4,$5 --screenshot=$O/$1.png "file://$M/$2?still=1&$3" >/dev/null 2>&1 && echo "$1"
}
all=(
 "01-uebersicht index.html _ 1440 1000"
 "02-container containers.html _ 1440 900"
 "03-container-logs container.html _ 1440 900"
 "04-caddy-editor caddy.html _ 1440 1000"
 "05-caddy-diff caddy.html sel=v41 1440 900"
 "06-heartbeats heartbeats.html _ 1440 900"
 "07-audit audit.html _ 1440 900"
 "08-login login.html _ 1440 800"
 "09-palette index.html open=palette 1440 900"
 "10-dialog-stop container.html open=dlg-stop 1440 900"
 "11-nur-lesend containers.html ro=1 1440 900"
 "12-hell-uebersicht index.html theme=light 1440 1000"
 "13-tablet-container containers.html _ 900 900"
 "20-mobil-uebersicht index.html _ 390 844"
 "21-mobil-container containers.html _ 390 844"
 "22-mobil-logs container.html _ 390 844"
 "23-mobil-heartbeats heartbeats.html ro=1 390 844"
 "24-mobil-caddy caddy.html _ 390 844"
 "25-mobil-audit audit.html _ 390 844"
 "26-mobil-login login.html _ 390 844"
 "27-mobil-dialog container.html open=dlg-restart 390 844"
)
for a in "${all[@]}"; do set -- $a; if [ $# -eq 5 ]; then :; fi; n=$1
  if [ -z "$FILTER" ] || [[ "$n" == *$FILTER* ]]; then shot $1 $2 $3 $4 $5; fi; done
