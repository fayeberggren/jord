#!/bin/bash
# zoom.sh <w> <h> <secs> <threads> <prefix> [name...]: 1 pc wide, seen from where the 10 pc pictures were taken.
cd /home/faye/.cache/jord/causes-opus; W=$1 H=$2 SE=$3 TH=$4 P=$5; shift 5; N="x=-6000 y=0 force=200 fov=5.34 dots=.2 field=5 wide=1 focus=0 most=340000 w=$W h=$H secs=$SE threads=$TH"
for n in "$@"; do case $n in
 cluster*) a="pick=128 from=.66 to=.8 around=3000 nth=0 pitchview=-89 exp=.05 right=-3.12 above=.23 eps=.003 clear=.05 fine=.002 stars=90000";;
 dark*) a="pick=128 from=.3 to=.45 around=3000 nth=9 pitchview=-45 yaw=0 exp=.13 right=-.94 above=-1.31 eps=.004 clear=.15 fine=.002 stars=600000";;
 remnant*) a="pick=512 kind=1 from=0 to=.75 around=2000 nth=3 pitchview=-89 exp=.05 right=9.3 above=9.4 eps=.01 clear=.1 fine=.002 stars=90000";; esac
 LIMIT=${LIMIT:-55} BIN=bin/final ./d.sh $P$n $N $a 2>&1 | grep -E "time|full|bricks" | cut -c1-160; done
