#!/usr/bin/env bash

set -euo pipefail

cd -- "$(dirname -- "${BASH_SOURCE[0]}")"

case "${1-}" in
    "")
        ;;
    install|test|run)
        ;;
    *)
        echo "Usage: $0 [install|test|run]" >&2
        exit 2
        ;;
esac

if (( $# > 1 )); then
    echo "Usage: $0 [install|test|run]" >&2
    exit 2
fi

cmake -S . -B build -DCMAKE_BUILD_TYPE=Release
cmake --build build --parallel

case "${1-}" in
    install)
        install -Dm755 build/jord "$HOME/.local/bin/jord"
        install -d "$HOME/.local/share/applications"
        printf '%s\n' \
            '[Desktop Entry]' \
            'Type=Application' \
            'Name=Jord' \
            'Comment=Vulkan voxel game' \
            "Exec=$HOME/.local/bin/jord" \
            'Terminal=false' \
            'Categories=Game;' \
            > "$HOME/.local/share/applications/jord.desktop"
        chmod 0644 "$HOME/.local/share/applications/jord.desktop"
        ;;
    test|run)
        ./build/jord
        ;;
esac
