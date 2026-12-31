#!/bin/bash
# t.sh [name=value...]: one check on one thread.
cd /home/faye/.cache/jord/causes-opus; taskset -c 8-15 nice -n 15 timeout 55 ${TB:-bin/drawt} out/zz$$.ppm seed=3 arms=2 pitch=.35 threads=1 secs=.2 eps=9 most=9 w=8 h=8 "$@" 2>&1 | grep -E "^lattices|^from|^a voxel|^all|error|fault|^story"
