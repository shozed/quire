# Builds from the sources that this file is among: scripts/bundle.sh --fedora
%global debug_package %{nil}
# With quire_program, it is of a program that is there already, which can be for another kind of processor.
%{?quire_program:%global __os_install_post %{nil}}

Name:           quire
# Until 27.1 versions were like 2027.1.22, which is higher. This comes before the version, and has to stay.
Epoch:          1
Version:        %{?quire_version}%{!?quire_version:0}
Release:        1%{?dist}
Summary:        Pages and databases in a folder of your own
License:        LicenseRef-Proprietary
URL:            https://github.com/shozed/quire
ExclusiveArch:  x86_64 aarch64

%if 0%{!?quire_program:1}
BuildRequires:  cargo
BuildRequires:  clang
BuildRequires:  cmake
BuildRequires:  desktop-file-utils
BuildRequires:  gcc-c++
BuildRequires:  pkgconfig(fontconfig)
BuildRequires:  pkgconfig(freetype2)
BuildRequires:  pkgconfig(wayland-client)
BuildRequires:  pkgconfig(x11-xcb)
BuildRequires:  pkgconfig(xcb)
BuildRequires:  pkgconfig(xkbcommon)
BuildRequires:  pkgconfig(xkbcommon-x11)
%endif

# These are only looked for when it runs, so that RPM does not see them.
Requires:       curl
Requires:       fontconfig
Requires:       hicolor-icon-theme
Requires:       libglvnd-egl
Requires:       libwayland-client
Requires:       libwayland-egl
Requires:       vulkan-loader
Requires:       xdg-desktop-portal
Requires:       xdg-utils
Recommends:     mesa-vulkan-drivers
Recommends:     google-noto-color-emoji-fonts
Recommends:     xdg-user-dirs
# Spelling. Those of other languages are called like this too.
Recommends:     hunspell-en-US
# Equations.
Recommends:     poppler-utils
Suggests:       texlive-collection-latexrecommended
# Pages as PDFs.
Suggests:       chromium

%description
Quire keeps notes, tasks and databases as Markdown files in a folder of your own. They stay yours, and other
apps, such as Obsidian, can open them too.

%build
%if 0%{!?quire_program:1}
# Those of Fedora are for a package with debug information, which this has none of. With them, it takes more
# than 8 GB of memory to link.
unset RUSTFLAGS
cargo build --release --locked
%endif

%install
scripts/stage.sh "%{!?quire_program:${CARGO_TARGET_DIR:-target}/release/quire}%{?quire_program}" %{buildroot}%{_prefix}

%check
%if 0%{!?quire_program:1}
desktop-file-validate %{buildroot}%{_datadir}/applications/co.shoze.quire.desktop
%endif

%files
%{_bindir}/quire
%{_datadir}/applications/co.shoze.quire.desktop
%{_datadir}/icons/hicolor/256x256/apps/co.shoze.quire.png
%{_datadir}/metainfo/co.shoze.quire.metainfo.xml
