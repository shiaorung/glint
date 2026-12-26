#!/usr/bin/env bash
# Builds the FFmpeg libraries Glint reads video with when Windows cannot: the
# decoders, containers and file protocol it uses, with dav1d built into avcodec
# for AV1, and nothing else. The result is LGPL v2.1 or later.
#
# Run it in MSYS2's UCRT64 shell, with these packages installed:
#
#   pacman -S make nasm diffutils mingw-w64-ucrt-x86_64-gcc \
#     mingw-w64-ucrt-x86_64-meson mingw-w64-ucrt-x86_64-ninja \
#     mingw-w64-ucrt-x86_64-pkgconf
#
#   crates/glint-setup/ffmpeg/build.sh <empty folder>
#
# The sources are downloaded into that folder unless already there, and checked
# against the hashes below. The four DLLs land in <folder>/bin with a SHA256
# list; set GLINT_FFMPEG to that folder to test or package them.
set -euo pipefail

ffmpeg_commit=fc652537fd46691a7f29c9dcd2de4aaca45cec6f
ffmpeg_url=https://github.com/FFmpeg/FFmpeg/archive/$ffmpeg_commit.tar.gz
ffmpeg_sha256=b16bb2c2a0affb8d50051d928d151b2879312e13a81f8fa3943b48fffdfcc56c
dav1d_version=1.5.5
dav1d_url=https://downloads.videolan.org/pub/videolan/dav1d/$dav1d_version/dav1d-$dav1d_version.tar.xz
dav1d_sha256=ca96b1d0ba3f01f55de7231d775892b64994ba061aaeeaaa4f662a390b3abf9e

[ $# -eq 1 ] || { echo "usage: $0 <folder>" >&2; exit 2; }
work=$(cd "$1" && pwd)
jobs=${JOBS:-4}
cd "$work"

fetch() { # url, sha256, file
  [ -f "$3" ] || curl -sSfL -o "$3" "$1"
  echo "$2 *$3" | sha256sum --check --quiet -
}
fetch "$ffmpeg_url" "$ffmpeg_sha256" ffmpeg-$ffmpeg_commit.tar.gz
fetch "$dav1d_url" "$dav1d_sha256" dav1d-$dav1d_version.tar.xz

# dav1d, as a static library linked into avcodec.
rm -rf dav1d-$dav1d_version dav1d-build prefix
tar -xJf dav1d-$dav1d_version.tar.xz
meson setup dav1d-build dav1d-$dav1d_version --prefix="$work/prefix" \
  --buildtype=release --default-library=static \
  -Denable_tools=false -Denable_tests=false -Denable_examples=false
ninja -C dav1d-build -j "$jobs" install

# FFmpeg. A source folder named ffmpeg-<7 hex digits> makes it report its
# version as 8.1.4-<those digits>. It is built in that folder, so the file
# names its asserts carry are relative and the same from any folder.
# mingw-w64 keeps clock_gettime and nanosleep in winpthreads, which is linked
# in rather than shipped as a DLL.
short=${ffmpeg_commit:0:7}
rm -rf ffmpeg-$short bin
mkdir ffmpeg-$short bin
tar -xzf ffmpeg-$ffmpeg_commit.tar.gz -C ffmpeg-$short --strip-components=1
cd ffmpeg-$short
PKG_CONFIG_PATH="$work/prefix/lib/pkgconfig" ./configure \
  --enable-shared --disable-static \
  --disable-programs --disable-doc --disable-debug \
  --disable-avdevice --disable-avfilter --disable-swresample \
  --disable-network --disable-autodetect --disable-everything \
  --disable-pthreads --enable-w32threads \
  --enable-libdav1d --pkg-config-flags=--static \
  --enable-decoder=h264,hevc,libdav1d,vp8,vp9,mpeg4,mpeg2video,prores,mjpeg \
  --enable-parser=h264,hevc,av1,vp8,vp9,mpeg4video,mpegvideo,mjpeg \
  --enable-demuxer=mov,matroska,avi \
  --enable-protocol=file \
  --extra-ldflags='-static-libgcc -s -Wl,--no-insert-timestamp' \
  --extra-libs=-l:libwinpthread.a \
  | tee ../configure.log
make -j "$jobs"
cd ..

dlls="libavutil/avutil-60.dll libavcodec/avcodec-62.dll libavformat/avformat-62.dll libswscale/swscale-9.dll"
for dll in $dlls; do cp "ffmpeg-$short/$dll" bin/; done

# Each DLL may import only Windows' own DLLs and the others built here, since
# Glint loads them from its own folder and System32 alone.
system=$(cygpath -u "$SYSTEMROOT")/System32
for dll in bin/*.dll; do
  for import in $(objdump -p "$dll" | sed -n 's/^\s*DLL Name: //p'); do
    case "$import" in
      avutil-60.dll | avcodec-62.dll | avformat-62.dll | api-ms-win-*) ;;
      *) [ -f "$system/$import" ] || {
        echo "$dll imports $import, which is not in Windows" >&2
        exit 1
      } ;;
    esac
  done
done

(cd bin && sha256sum *.dll | tee SHA256)
