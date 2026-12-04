#!/bin/sh
set -eu

# In a checkout, install a local debug build with bundled AI: ./install.sh --dev
dev=false
binary=''
case ${1-} in
    --dev)
        [ "$#" -eq 1 ] || { echo 'Usage: install.sh --dev' >&2; exit 2; }
        project_dir=$(CDPATH= cd -P "$(dirname "$0")" && pwd)
        dev=true
        ;;
    --binary)
        [ "$#" -eq 2 ] && [ -f "$2" ] || { echo 'Usage: install.sh --binary FILE' >&2; exit 2; }
        binary=$2
        ;;
    '') ;;
    *)
        echo 'Usage: install.sh [--binary FILE | --dev]' >&2
        exit 2
        ;;
esac

: "${HOME:?Cannot locate the user home directory}"
root_dir="$HOME/.zfr"
install_dir="$root_dir/self"
stage=$(mktemp -d "$HOME/.zfr-install.XXXXXXXX")
fresh="$stage/new"
lock="$HOME/.zfr-install.lock"
locked=false
cleanup() {
    if [ -e "$stage/old" ] || [ -L "$stage/old" ]; then
        if [ ! -e "$root_dir" ] && [ ! -L "$root_dir" ]; then
            mv "$stage/old" "$root_dir"
        fi
    fi
    if [ -e "$stage/old" ] || [ -L "$stage/old" ]; then
        echo "Previous installation remains at $stage/old" >&2
    else
        rm -rf "$stage"
    fi
    if [ "$locked" = true ]; then rmdir "$lock"; fi
}
trap cleanup EXIT
trap 'exit 1' HUP INT TERM
mkdir -p "$fresh/self" "$fresh/workspace" "$fresh/cache" "$fresh/ai"
if [ "$dev" = true ]; then
    (
        cd "$project_dir"
        cargo install --debug --locked --no-track --path . --root "$stage" --bin zfr --features bundled-ai
    )
    mv "$stage/bin/zfr" "$stage/zfr.tmp"
elif [ -n "$binary" ]; then
    cp -- "$binary" "$stage/zfr.tmp"
    assets=$(dirname "$binary")/assets
    if [ -d "$assets" ]; then cp -R "$assets" "$fresh/self/assets"; fi
else
    case $(uname -s) in
        Linux) platform=linux ;;
        Darwin) platform=macos ;;
        *) echo 'Unsupported operating system.' >&2; exit 1 ;;
    esac
    case $(uname -m) in
        x86_64|amd64) arch=x86_64 ;;
        arm64|aarch64) arch=arm64 ;;
        *) echo 'Unsupported CPU architecture.' >&2; exit 1 ;;
    esac
    variant=''
    if [ "$arch" = x86_64 ]; then
        if [ "$platform" = linux ] && [ -r /proc/cpuinfo ] &&
            awk '/^flags[[:space:]]*:/ { seen=1; if ($0 !~ /(^|[[:space:]])avx2([[:space:]]|$)/ || $0 !~ /(^|[[:space:]])fma([[:space:]]|$)/) bad=1 } END { exit !(seen && !bad) }' /proc/cpuinfo; then
            variant='-avx2'
        elif [ "$platform" = macos ] &&
            sysctl -n machdep.cpu.leaf7_features 2>/dev/null | grep -Eq '(^|[[:space:]])AVX2([[:space:]]|$)' &&
            sysctl -n machdep.cpu.features 2>/dev/null | grep -Eq '(^|[[:space:]])FMA([[:space:]]|$)'; then
            variant='-avx2'
        fi
    fi
    base="https://github.com/ixasync/zfr/releases/latest/download/zfr-$platform-$arch"
    if [ -n "$variant" ]; then
        if ! curl --fail --show-error --silent --location --retry 3 "$base$variant" --output "$stage/zfr.tmp"; then
            rm -f "$stage/zfr.tmp"
            variant=''
            curl --fail --show-error --silent --location --retry 3 "$base" --output "$stage/zfr.tmp"
        fi
    else
        curl --fail --show-error --silent --location --retry 3 "$base" --output "$stage/zfr.tmp"
    fi
    variant_label=${variant#-}
    printf 'Selected %s binary for %s-%s.\n' "${variant_label:-generic}" "$platform" "$arch"
fi
[ -s "$stage/zfr.tmp" ] || { echo 'The binary is empty.' >&2; exit 1; }
chmod 755 "$stage/zfr.tmp"
mv "$stage/zfr.tmp" "$fresh/self/zfr"

configure_path() {
    path_line='case ":$PATH:" in *":$HOME/.zfr/self:"*) ;; *) export PATH="$HOME/.zfr/self:$PATH" ;; esac'
    login_shell=${SHELL:-sh}
    case ${login_shell##*/} in
        zsh) set -- "${ZDOTDIR:-$HOME}/.zshrc" ;;
        bash)
            set -- "$HOME/.bashrc"
            for profile in "$HOME/.bash_profile" "$HOME/.bash_login" "$HOME/.profile"; do
                if [ -f "$profile" ] || [ "$profile" = "$HOME/.profile" ]; then
                    set -- "$@" "$profile"
                    break
                fi
            done
            ;;
        fish)
            fish_profile="${XDG_CONFIG_HOME:-$HOME/.config}/fish/conf.d"
            mkdir -p "$fish_profile"
            set -- "$fish_profile/zfr.fish"
            path_line='fish_add_path "$HOME/.zfr/self"'
            ;;
        *) set -- "$HOME/.profile" ;;
    esac
    for profile do
        if ! grep -Fqx "$path_line" "$profile" 2>/dev/null; then
            printf '\n%s\n' "$path_line" >> "$profile"
        fi
    done
}
mkdir "$lock" || { echo "Cannot acquire installer lock: $lock" >&2; exit 1; }
locked=true
configure_path
if [ -e "$root_dir" ] || [ -L "$root_dir" ]; then
    mv "$root_dir" "$stage/old"
fi
mv "$fresh" "$root_dir"
rm -rf "$stage/old"
printf 'Installed %s/zfr. Open a new terminal and run zfr -h.\n' "$install_dir"
