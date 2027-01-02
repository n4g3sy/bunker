# The .rpm of a binary that is built already, from the root of the checkout:
# rpmbuild -bb packaging/fedora/bunker.spec -D "checkout $PWD" -D "version_ $(packaging/version)"
%global debug_package %{nil}
%global id io.github.n4g3sy.Bunker

Name:           bunker
Version:        %{version_}
Release:        1%{?dist}
Summary:        Player for your Silo server and your IPTV playlists
License:        MIT
URL:            https://github.com/n4g3sy/bunker
ExclusiveArch:  x86_64 aarch64
# The libraries it is linked to are found by rpmbuild. These are opened while it runs.
Requires:       hicolor-icon-theme
Requires:       mpv-libs%{?_isa} >= 0.38
Requires:       libglvnd-egl%{?_isa}
Requires:       libwayland-client%{?_isa}
Requires:       vulkan-loader%{?_isa}
Requires:       mesa-vulkan-drivers%{?_isa}
# ssh-keygen, which checks who signed an update.
Requires:       openssh
Recommends:     gnome-keyring
Recommends:     xdg-desktop-portal
Recommends:     polkit
Recommends:     curl
Recommends:     yt-dlp
Suggests:       deno
Suggests:       python3-secretstorage

%description
Bunker plays the films and series of a Silo server, and the channels of M3U
playlists and Xtream logins, with a TV guide. It is a native Wayland
application with hardware decoding through mpv. It comes with no content.

%install
%{checkout}/packaging/install.sh %{checkout}/target/release/bunker %{buildroot}%{_prefix} update
strip %{buildroot}%{_bindir}/bunker

%files
%{_bindir}/bunker
%{_datadir}/applications/%{id}.desktop
%{_datadir}/icons/hicolor/*/apps/%{id}.*
%{_prefix}/lib/bunker
%{_datadir}/polkit-1/actions/%{id}.policy
%{_datadir}/metainfo/%{id}.metainfo.xml
%license %{_datadir}/licenses/bunker
