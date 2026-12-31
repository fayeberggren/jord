#!/bin/bash
# big.sh <picture> [name=value...]: one picture of 1.280 x 720 on four threads.
cd /home/faye/.cache/jord/causes-opus; o=$1; shift; LIMIT=${LIMIT:-170} ./d.sh $o "$@" w=1280 h=720 threads=${TH:-3} secs=${SECS:-35} most=250000 2>&1 | grep -vE "^w=" 
