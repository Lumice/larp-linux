#!/usr/bin/env bash
# larp-linux: start the game. The first time, give the game's folder (the
# one with game_scarlett_master.exe); it is saved for later starts:
#   ./play.sh /path/to/game
# Then just ./play.sh (also as a Steam "non-Steam game"). Options:
# larp-options.ini. Run ./linux/setup.sh once before the first start.
# All arguments go to linux/run.sh (./play.sh --help).
set -euo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
exec "$here/linux/run.sh" "$@"
