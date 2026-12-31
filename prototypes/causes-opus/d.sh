#!/bin/sh
# d.sh <picture> [name=value...]: draws out/<picture>.png on CPUs 8-15.
cd /home/faye/.cache/jord/causes-opus; o=$1; shift
taskset -c 8-15 nice -n 15 timeout ${LIMIT:-50} ${BIN:-bin/draw} out/$o.ppm "$@" && magick out/$o.ppm out/$o.png && rm -f out/$o.ppm
