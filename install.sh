#!/bin/sh
set -eu

# In a checkout, install a local debug build: ./install.sh --dev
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

root_dir="$HOME/.zfr"
install_dir="$root_dir/self"
mkdir -p "$install_dir" "$root_dir/workspace" "$root_dir/cache" "$root_dir/ai"
stage=$(mktemp -d "$install_dir/.install.XXXXXXXX")
trap 'rm -rf "$stage"' EXIT
trap 'exit 1' HUP INT TERM
if [ "$dev" = true ]; then
    cargo install --debug --locked --no-track --path "$project_dir" --root "$stage" --bin zfr
    mv "$stage/bin/zfr" "$stage/zfr.tmp"
elif [ -n "$binary" ]; then
    cp -- "$binary" "$stage/zfr.tmp"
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
    url="https://github.com/ixasync/zfr/releases/latest/download/zfr-$platform-$arch"
    curl --fail --show-error --silent --location "$url" --output "$stage/zfr.tmp"
fi
[ -s "$stage/zfr.tmp" ] || { echo 'The binary is empty.' >&2; exit 1; }
chmod 755 "$stage/zfr.tmp"
mv -f "$stage/zfr.tmp" "$install_dir/zfr"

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
configure_path
printf 'Installed %s/zfr. Open a new terminal and run zfr -h.\n' "$install_dir"
