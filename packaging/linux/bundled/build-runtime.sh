#!/bin/sh
# Build the GTK 4 stack that Reze's AppImage carries, for distributions
# whose own GTK or Pango is too old (Ubuntu 22.04, Debian 12, openSUSE Leap
# 15.6, RHEL/Alma/Rocky 9, Fedora 39). Runs in an AlmaLinux 9 container, so
# the result needs only glibc 2.34; everything newer than RHEL 9 has is
# built here into PREFIX:
#
#   packaging/linux/bundled/build-runtime.sh [PREFIX]   (default /opt/reze-runtime)
#
# Then build Reze against it (PKG_CONFIG_PATH=PREFIX/lib/pkgconfig) and run
# `package.py appimage --runtime PREFIX`, which copies what the binary links
# into the AppImage. Versions are pinned with their SHA-256; JOBS sets -j.
# DEPS_ONLY=1 installs the build dependencies only, SKIP_DEPS=1 skips them.
set -eu
PREFIX="${1:-/opt/reze-runtime}"
JOBS="${JOBS:-$(nproc)}"
SRC="${RUNTIME_SRC:-/tmp/reze-runtime-src}"

# name version sha256 url
PACKAGES="
glib 2.84.4 8a9ea10943c36fc117e253f80c91e477b673525ae45762942858aef57631bb90 https://download.gnome.org/sources/glib/2.84/glib-2.84.4.tar.xz
graphene 1.10.8 a37bb0e78a419dcbeaa9c7027bcff52f5ec2367c25ec859da31dfde2928f279a https://download.gnome.org/sources/graphene/1.10/graphene-1.10.8.tar.xz
gdk-pixbuf 2.42.12 b9505b3445b9a7e48ced34760c3bcb73e966df3ac94c95a148cb669ab748e3c7 https://download.gnome.org/sources/gdk-pixbuf/2.42/gdk-pixbuf-2.42.12.tar.xz
pango 1.54.0 8a9eed75021ee734d7fc0fdf3a65c3bba51dfefe4ae51a9b414a60c70b2d1ed8 https://download.gnome.org/sources/pango/1.54/pango-1.54.0.tar.xz
gtk 4.14.5 5547f2b9f006b133993e070b87c17804e051efda3913feaca1108fa2be41e24d https://download.gnome.org/sources/gtk/4.14/gtk-4.14.5.tar.xz
"

if [ "${SKIP_DEPS-}" != 1 ]; then
    dnf -y -q install dnf-plugins-core epel-release
    dnf config-manager --set-enabled crb
    dnf -y -q install gcc gcc-c++ make git xz tar python3-pip pkgconf-pkg-config gettext patchelf file \
        cairo-devel cairo-gobject-devel harfbuzz-devel fribidi-devel freetype-devel fontconfig-devel \
        libepoxy-devel libpng-devel libjpeg-turbo-devel libtiff-devel libxkbcommon-devel \
        wayland-devel wayland-protocols-devel libdrm-devel mesa-libEGL-devel mesa-libGL-devel \
        libX11-devel libXi-devel libXrandr-devel libXcursor-devel libXdamage-devel libXfixes-devel \
        libXinerama-devel libXext-devel libXrender-devel libffi-devel pcre2-devel zlib-devel \
        librsvg2 librsvg2-tools enchant2-devel hunspell-en-US shared-mime-info
    python3 -m pip install -q 'meson==1.7.2' 'ninja==1.11.1.4' packaging
fi
[ "${DEPS_ONLY-}" != 1 ] || exit 0

mkdir -p "$SRC"
export PKG_CONFIG_PATH="$PREFIX/lib/pkgconfig:$PREFIX/share/pkgconfig"
export LD_LIBRARY_PATH="$PREFIX/lib"
export PATH="$PREFIX/bin:/usr/local/bin:$PATH"

build() { # NAME VERSION SHA URL MESON-OPTIONS…
    name=$1 ver=$2 sha=$3 url=$4; shift 4
    # Each finished part leaves a stamp, so a rerun resumes.
    if [ -f "$PREFIX/.built-$name-$ver" ]; then echo "have $name $ver"; return 0; fi
    tarball="$SRC/${url##*/}"
    [ -f "$tarball" ] || curl -fsSL --retry 3 -o "$tarball" "$url"
    echo "$sha  $tarball" | sha256sum -c - >/dev/null
    rm -rf "$SRC/$name-$ver"
    tar -xf "$tarball" -C "$SRC"
    (cd "$SRC/$name-$ver" &&
        meson setup _build --prefix="$PREFIX" --libdir=lib --buildtype=release -Db_lto=false "$@" >/dev/null &&
        ninja -C _build -j "$JOBS" >/dev/null && ninja -C _build install >/dev/null)
    touch "$PREFIX/.built-$name-$ver"
    echo "built $name $ver"
}

field() { echo "$PACKAGES" | awk -v n="$1" -v f="$2" '$1 == n { print $f }'; }

build glib "$(field glib 2)" "$(field glib 3)" "$(field glib 4)" \
    -Dselinux=disabled -Dlibmount=disabled -Dintrospection=disabled -Dtests=false -Dman-pages=disabled \
    -Ddocumentation=false -Dsysprof=disabled -Dglib_debug=disabled -Dnls=enabled
build graphene "$(field graphene 2)" "$(field graphene 3)" "$(field graphene 4)" \
    -Dintrospection=disabled -Dtests=false -Dinstalled_tests=false -Dgtk_doc=false
# Relocatable: the loaders and loaders.cache are found next to the binary
# (bin/../lib), so the AppImage needs no GDK_PIXBUF_* variables, which would
# leak into the programs Reze starts. Images are recognised by the
# loaders' own signatures, not the system's MIME database (which a minimal
# system may lack).
build gdk-pixbuf "$(field gdk-pixbuf 2)" "$(field gdk-pixbuf 3)" "$(field gdk-pixbuf 4)" \
    -Drelocatable=true -Dgio_sniffing=false -Dbuiltin_loaders=png,jpeg -Dtiff=disabled -Dothers=disabled -Dintrospection=disabled \
    -Dman=false -Dgtk_doc=false -Dtests=false -Dinstalled_tests=false
build pango "$(field pango 2)" "$(field pango 3)" "$(field pango 4)" \
    -Dintrospection=disabled -Dbuild-testsuite=false -Dbuild-examples=false -Dgtk_doc=false \
    -Dfontconfig=enabled -Dfreetype=enabled -Dcairo=enabled -Dlibthai=disabled -Dxft=disabled -Dsysprof=disabled
# GL renderer only (Vulkan would need the host's libvulkan); no GStreamer or
# CUPS modules (the host's plugins would not match).
build gtk "$(field gtk 2)" "$(field gtk 3)" "$(field gtk 4)" \
    -Dmedia-gstreamer=disabled -Dprint-cups=disabled -Dprint-cpdb=disabled -Dvulkan=disabled \
    -Dintrospection=disabled -Ddocumentation=false -Dman-pages=false -Dbuild-demos=false -Dbuild-examples=false \
    -Dbuild-tests=false -Dbuild-testsuite=false -Dx11-backend=true -Dwayland-backend=true -Dbroadway-backend=true \
    -Dcolord=disabled -Dcloudproviders=disabled -Dsysprof=disabled -Dtracker=disabled
echo "$PACKAGES" | awk 'NF { print $1, $2 }' > "$PREFIX/VERSIONS"
echo "GTK runtime in $PREFIX:"; cat "$PREFIX/VERSIONS"
