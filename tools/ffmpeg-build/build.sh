#!/usr/bin/env bash
set -euo pipefail

# Build a standalone Windows executable on Ubuntu with MinGW-w64.
# Match the comparison build's FFmpeg and encoder dependency commits.
ffmpeg_rev=e22a4510c982b048945052bd6a503475014b7ba0
nvcodec_rev=ced4f8eba3ba5dd431932cba17928f0dffdaeb2b # 13.0.19.2.0
amf_rev=57ee0cfb0e1a08d9041f77435653794c1b012be0 # 1.5.3
libvpl_rev=412c5cffe3022d5ebb8a955c3b30afe7bd2e3929 # 2.17.0
cross=x86_64-w64-mingw32-
jobs=$(nproc)

output=$(realpath -m "$1")
mkdir -p "$output"
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
prefix="$work/prefix"

fetch_source() {
    local repo="$1" revision="$2" destination="$work/$3"
    mkdir -p "$destination"
    git -C "$destination" init -q
    git -C "$destination" fetch -q --depth 1 "$repo" "$revision"
    git -C "$destination" checkout -q --detach FETCH_HEAD
}

fetch_source https://github.com/FFmpeg/FFmpeg.git "$ffmpeg_rev" ffmpeg
fetch_source https://github.com/FFmpeg/nv-codec-headers.git "$nvcodec_rev" nvcodec
fetch_source https://github.com/GPUOpen-LibrariesAndSDKs/AMF.git "$amf_rev" amf
fetch_source https://github.com/intel/libvpl.git "$libvpl_rev" libvpl

make -C "$work/nvcodec" PREFIX="$prefix" install
cp -R "$work/amf/amf/public/include" "$prefix/include/AMF"

cmake -S "$work/libvpl" -B "$work/libvpl-build" -G Ninja \
    -DCMAKE_SYSTEM_NAME=Windows -DCMAKE_SYSTEM_PROCESSOR=x86_64 \
    -DCMAKE_C_COMPILER="${cross}gcc-posix" -DCMAKE_CXX_COMPILER="${cross}g++-posix" \
    -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX="$prefix" -DCMAKE_INSTALL_LIBDIR=lib \
    -DBUILD_SHARED_LIBS=OFF -DBUILD_TESTS=OFF -DBUILD_EXAMPLES=OFF
cmake --build "$work/libvpl-build" --parallel "$jobs"
cmake --install "$work/libvpl-build"
# FFmpeg links as C; the static dispatcher also needs the MinGW C++ runtime.
sed -i '/^Libs\.private:/s/$/ -lstdc++/' "$prefix/lib/pkgconfig/vpl.pc"

export PKG_CONFIG_LIBDIR="$prefix/lib/pkgconfig"
unset PKG_CONFIG_PATH
cd "$work/ffmpeg"

# FFmpeg inserts graph plumbing automatically for -t, pixel format and audio
# resampling. Keep common WAV PCM/ADPCM and content-probed MP3/Ogg/FLAC.
# lavfi's color input is decoded as a wrapped frame before H.264 encoding.
./configure \
    --target-os=mingw32 --arch=x86_64 --cross-prefix="$cross" \
    --cc="${cross}gcc-posix" --cxx="${cross}g++-posix" \
    --enable-version3 --enable-static --disable-shared \
    --pkg-config=pkg-config --pkg-config-flags=--static \
    --extra-cflags="-I$prefix/include" --extra-ldflags=-static \
    --disable-everything --disable-autodetect \
    --disable-doc --disable-ffplay --disable-ffprobe --disable-network --disable-debug \
    --enable-w32threads --enable-d3d11va --enable-dxva2 \
    --enable-ffnvcodec --enable-nvenc --enable-amf --enable-libvpl --enable-mediafoundation \
    --enable-swscale --enable-swresample --enable-avfilter --enable-avdevice \
    --enable-encoder=h264_nvenc,h264_amf,h264_qsv,h264_mf,aac,pcm_f32le,wrapped_avframe \
    --enable-decoder=rawvideo,wrapped_avframe,pcm_s16le,pcm_s24le,pcm_s32le,pcm_u8,pcm_f32le,pcm_f64le,pcm_alaw,pcm_mulaw,adpcm_ms,adpcm_ima_wav,mp3,mp3float,vorbis,opus,flac \
    --enable-demuxer=rawvideo,pcm_f32le,wav,mp3,ogg,flac \
    --enable-muxer=mp4,pcm_f32le,null \
    --enable-parser=mpegaudio,vorbis,opus,flac \
    --enable-protocol=file,pipe \
    --enable-indev=lavfi \
    --enable-filter=buffer,buffersink,abuffer,abuffersink,color,scale,format,aformat,aresample,null,anull,trim,atrim,setpts,asetpts \
    || { tail -n 120 ffbuild/config.log; exit 1; }

# Configure may omit a requested encoder if the corresponding SDK is missing.
for encoder in H264_NVENC H264_AMF H264_QSV H264_MF; do
    if ! grep -qx "#define CONFIG_${encoder}_ENCODER 1" config_components.h; then
        echo "Requested encoder missing: $encoder" >&2
        exit 1
    fi
done
make -j "$jobs" ffmpeg.exe
"${cross}strip" -o "$output/ffmpeg.exe" ffmpeg.exe

{
    printf '%s\n\n' 'FFmpeg - GNU LGPLv3'
    cat COPYING.LGPLv3
    printf '\n%s\n\n' 'GNU GPLv3 (referenced by LGPLv3)'
    cat COPYING.GPLv3
    printf '\n%s\n\n' 'Intel libvpl'
    cat "$work/libvpl/LICENSE"
    printf '\n%s\n\n' 'AMD AMF'
    cat "$work/amf/LICENSE.txt"
    printf '\n%s\n' 'nv-codec-headers - per-header copyright and license notices'
    for header in "$work/nvcodec/include/ffnvcodec/"*.h; do
        printf '\n--- %s ---\n' "${header##*/}"
        sed -n '1,/^ *[*]\//p' "$header"
    done
} > "$output/LICENSE.txt"
(cd "$output" && sha256sum ffmpeg.exe > SHA256SUMS)
