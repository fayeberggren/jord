#!/bin/bash
# run.sh: compiles each kernel with the driver of the Radeon in a sandbox that has no graphics chip, and prints how many instructions it has.
cd /home/faye/.cache/jord/causes-opus/cost; W=/home/faye/.cache/jord/work; rm -f *.spv
for f in *.comp; do glslc --target-env=vulkan1.3 -O -I. $f -o ${f%.comp}.spv || exit 1; done
timeout 50 bwrap --unshare-all --die-with-parent --new-session --ro-bind / / --dev /dev --proc /proc --tmpfs /sys --tmpfs /tmp --bind $PWD $PWD --unsetenv WAYLAND_DISPLAY --unsetenv WAYLAND_SOCKET --unsetenv DISPLAY --setenv XDG_RUNTIME_DIR /tmp --setenv VK_DRIVER_FILES /usr/share/vulkan/icd.d/radeon_icd.json --setenv VK_LOADER_LAYERS_DISABLE '~implicit~' --setenv AMDGPU_GPU_ID gfx1201 --setenv MESA_SHADER_CACHE_DISABLE true --setenv RADV_DEBUG shaders,shaderstats taskset -c 8-15 nice -n 15 env LD_PRELOAD=$W/shim.so ./one *.spv > isa.txt 2>&1
grep -aE "^@@|^device|^(Instructions|VALU|SALU|VMEM|SMEM|Inverse Throughput|Code size|Branches|SGPRs|VGPRs)" isa.txt | awk '/^device/{print;next} /^@@/{if(n)print n,l; n=$2; l=""; next} {gsub(/ +/," "); l=l" | "$0} END{print n,l}'
