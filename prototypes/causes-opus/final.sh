#!/bin/bash
# final.sh: every picture of the report, with one program (bin/final), on TH threads. ONLY="name name" draws those alone.
cd /home/faye/.cache/jord/causes-opus; export BIN=bin/final TH=${TH:-3} LIMIT=400
b(){ [ -z "$ONLY" ] || [[ " $ONLY " = *" $1 "* ]] || return; echo "== $1 $(date +%T)"; SECS=$2 ./big.sh final-$1 "${@:3}"; }
z(){ [ -z "$ONLY" ] || [[ " $ONLY " = *" $1 "* ]] || return; echo "== $1 $(date +%T)"; ./zoom.sh 1280 720 60 $TH final- $1; }
D="bhyd=300 births=5 dust=.005 eps=.02"; G3="seed=3 arms=2 pitch=.35 spur=8 eddy=1.2 $D"
NB="x=-6000 y=0 force=200 fov=50 dots=.2 field=5"; S="stars=90000"; M="stars=600000"
CL="pick=128 from=.66 to=.8 around=3000 nth=0 pitchview=-89"; RE="pick=512 kind=1 from=0 to=.75 around=2000 nth=3 pitchview=-89"; DA="pick=128 from=.3 to=.45 around=3000 nth=9 pitchview=-45 yaw=0"
b dark-100 25 $DA exp=.13 wide=110 eps=.08 $NB $M
b cluster-100 25 $CL exp=.05 wide=100 eps=.05 $NB $S
b remnant-100 35 $RE exp=.1 wide=80 eps=.3 focus=26 $NB $S
b spiral-above 30 $G3 dist=33000 exp=1 pitchview=-88
b spiral-inclined 30 seed=5 arms=4 pitch=.28 bulge=15 spur=6 $D dist=27000 exp=1 pitchview=-38
b spiral-edge 30 $G3 dist=30000 exp=.9 pitchview=-2
b from-inside 40 dust=.002 eps=.02 $G3 x=-8000 y=0 z=20 dist=0 yaw=0 pitchview=0 fov=90 exp=.17 force=60 dots=.05 field=3 stars=700000 deep=3000
b dark-10 40 $DA exp=.13 wide=10 above=-1 eps=.1 focus=4 fine=.02 $NB $M
b remnant-10 40 $RE exp=.12 wide=10 right=8.6 above=10 eps=.15 focus=4 fine=.02 $NB $S
b cluster-10 60 $CL exp=.05 wide=10 right=-2.5 above=0 eps=.15 focus=4 clear=.2 fine=.02 $NB $S
b age.30 25 $CL age=.30 exp=.15 wide=65 above=3 eps=.05 $NB $M
b age.50 25 $CL age=.50 exp=.05 wide=65 above=3 eps=.05 $NB $S
b age.70 25 $CL age=.70 exp=.05 wide=65 above=3 eps=.05 $NB $S
b age.85 25 $CL age=.85 exp=.12 wide=65 above=3 eps=.05 $NB $M
b region-1000 35 seed=5 births=2.5 x=-6000 y=0 wide=1000 pitchview=-60 eps=.05 exp=.2 fov=50 force=60 dots=.05 stars=200000 field=3
z dark-1; z cluster-1; z remnant-1
b irregular 30 seed=8 arms=0 bulge=.4 old=.1 births=5 lop=1.4 eddy=2.6 top=2600 speed=60 rise=2500 disc=1500 gas=2200 hole=1 gash=160 eps=.03 dist=17000 bhyd=300 exp=.7 pitchview=-60
b irregular-other-seed 30 seed=14 arms=0 bulge=.3 old=.1 births=5 lop=1.8 eddy=3 top=3500 speed=50 rise=2500 disc=1300 gas=2000 hole=1 gash=180 eps=.03 dist=16000 bhyd=300 exp=.7 pitchview=-50
b spiral-other-seed 30 seed=21 arms=3 pitch=.3 eddy=1 spur=6 $D dist=30000 exp=1 pitchview=-55
echo all done
