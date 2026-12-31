#!/bin/bash
# tests.sh: every number of the report, on one thread. Writes tests.log.
cd /home/faye/.cache/jord/causes-opus; export TB=bin/final; N="pick=128 from=.5 to=.9 around=3000 nth=0 wide=40"
sed 's/timeout 55/timeout 400/' t.sh > t-long.sh; chmod +x t-long.sh; t(){ echo "# $*"; ./t-long.sh "$@" | grep -v ^story; }
for w in 64 4 .5 .0625 .0078; do t test=1 tw=$w exact=1 far=.02 cnt=24; done; t test=1 tw=1 exact=1 far=.02 cnt=24 $N; t test=1 tw=.125 exact=1 far=.02 cnt=24 $N
t test=2 tw=16 far=.02 cnt=60; t test=2 tw=64 far=.02 cnt=60; t test=2 tw=1 far=.02 cnt=60; t test=2 tw=2 far=.02 cnt=60 $N; t test=2 tw=.5 far=.02 cnt=60 $N
t test=4 tw=4 far=.02 cnt=60; t test=4 tw=1 far=.02 cnt=60 $N; t test=4 tw=1 far=0 cnt=60 $N
t test=5 tw=16 far=.02 cnt=60; t test=5 tw=1 far=.02 cnt=60; t test=5 tw=1 far=.02 cnt=60 $N
t test=3 tw=512 far=.02 bent=2; t test=3 tw=512 far=.02; t test=3 tw=512 far=.02 bent=2 eddy=1.2; t test=3 tw=512 far=.02 eddy=1.2
echo all done
