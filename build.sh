#!/bin/sh

set -eu

repo_dir="$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)"
cd -- "$repo_dir"

usage() {
    printf 'usage: %s [release|test|run|install|update]\n' "${0##*/}" >&2
}

if [ "$#" -gt 1 ]; then
    usage
    exit 2
fi

case "${1-}" in
    ''|release)
        cargo build --locked --release --jobs 4
        cargo build --locked --release --jobs 4 --target x86_64-pc-windows-gnu
        ;;
    test)
        exec cargo test --locked --jobs 4
        ;;
    run)
        cargo build --locked --release --jobs 4
        exec "$repo_dir/target/release/jord"
        ;;
    install)
        if [ "$(id -u)" -eq 0 ]; then
            printf 'error: install is per-user; run sh build.sh install without sudo\n' >&2
            exit 1
        fi
        cargo build --locked --release --jobs 4
        install -Dm755 target/release/jord "$HOME/.local/bin/jord"
        install -Dm644 jord.desktop "$HOME/.local/share/applications/jord.desktop"
        ;;
    update)
        if ! git diff --quiet || ! git diff --cached --quiet; then
            printf 'error: commit or stash tracked local changes before updating\n' >&2
            exit 1
        fi
        git pull --ff-only
        ;;
    *)
        usage
        exit 2
        ;;
esac
