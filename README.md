# Jord

Jord is a C++23 Vulkan voxel game project. The current executable opens an
undecorated GLFW window and ray casts a solid 64x64x64-voxel chunk at the
origin with Amanatides and Woo grid traversal. Chunks are grouped into regions
that measure 8x8x8 chunks.

## Requirements

- CMake 3.25 or newer
- Ninja
- A C and C++ toolchain with C++23 support
- `glslc`
- Linux development files for X11, Wayland, and xkbcommon
- A MinGW-w64 x86-64 cross-compiler for Windows release builds
- A Vulkan-capable graphics driver at runtime

The build downloads pinned GLFW and Vulkan-Headers sources. GLFW, the shaders,
the C++ runtime, and the compiler runtime are part of the executable. Vulkan is
loaded from the graphics driver when Jord starts.

## Build both release executables

Run the release helper on Linux:

```sh
./build.sh release
```

The command writes the Linux executable to `build/release/jord` and the Windows
executable to `build/windows-release/jord.exe`.

## Build or run only the Linux executable

Use the presets directly for a Debug build:

```sh
cmake --preset debug
cmake --build --preset debug
./build/debug/jord
```

`./build.sh test`, `./build.sh run`, and `./build.sh install` build only the
Linux executable. The install command copies that executable and
`jord.desktop` under `$HOME/.local`.
