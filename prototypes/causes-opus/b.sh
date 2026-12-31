#!/bin/bash
# b.sh: builds the parts of bin/draw that changed, each on its own, at most four at a time on CPUs 8-15.
cd /home/faye/.cache/jord/causes-opus; mkdir -p bin obj
F="-march=native -ffast-math -fopenmp-simd -w"
one(){ u=$1; o=-O2; case $u in foam|press|undo|blow) o="-O2 -ftree-vectorize -mprefer-vector-width=512";; esac
 [ obj/$u.o -nt src/$u.c ] && [ obj/$u.o -nt src/gen.h ] && { [ $u = foam ] || [ $u = press ] || [ obj/$u.o -nt src/events.h ]; } && return
 taskset -c 8-15 nice -n 15 gcc $o $F -c -o obj/$u.o src/$u.c && echo "built $u at $(date +%T)"; }
export -f one; export F; echo "start $(date +%T)"
printf '%s\n' blow foam foamd undo press tell draw | xargs -P 4 -I{} bash -c 'one {}' || { echo "build failed"; exit 1; }
taskset -c 8-15 nice -n 15 gcc -o bin/draw obj/{blow,foam,foamd,undo,press,tell,draw}.o -lm -lpthread && echo "linked at $(date +%T)"
