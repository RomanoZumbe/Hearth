#!/bin/sh
# Generate the test libraries (sine tones, tagged) into $1. Needs ffmpeg. Deterministic.
set -e
out=${1:?usage: gen_music.sh DIR}
tone() { # file freq seconds rate channels codec-args... tags...
    f=$1 freq=$2 dur=$3 rate=$4 ch=$5; shift 5
    mkdir -p "$(dirname "$f")"
    ffmpeg -loglevel error -y -f lavfi -i "sine=frequency=$freq:duration=$dur:sample_rate=$rate" -ac "$ch" "$@" "$f"
}
# mixes: six artists in six genres, two albums of five short tracks each (the Mixes plugin's
# mixes, moods and radio; made on their own so older test folders get them too)
if [ ! -f "$out/.done-mixes" ]; then
    n=0 k=0
    for ag in "Calm Waters:Ambient:1995" "Quartet Nine:Classical:1970" "Blue Hour:Jazz:1962" "Loud Engines:Rock:1991" "Night Floor:House:2012" "Block Words:Hip Hop:2004"; do
        k=$((k + 1)); a=${ag%%:*}; rest=${ag#*:}; g=${rest%%:*}; y=${rest#*:}
        for al in 1 2; do
            for i in 1 2 3 4 5; do
                n=$((n + 1))
                tone "$out/mixes/$k-$al/0$i.flac" $((200 + n * 7 + i * 13)) 2 22050 1 -metadata title="$a $al.$i" -metadata artist="$a" \
                    -metadata album="$a $al" -metadata track=$i -metadata date=$((y + al)) -metadata genre="$g" -sample_fmt s16
            done
        done
    done
    touch "$out/.done-mixes"
fi
[ -f "$out/.done" ] && exit 0
# basic: four small albums (16-bit FLAC with cover, 24/96 FLAC compilation, MP3, a long track)
for i in 1 2 3; do
    tone "$out/basic/a1/0$i.flac" $((300 * i)) 4 44100 1 -metadata title="Tone $i" -metadata artist="Test Band" \
        -metadata album="First Light" -metadata track=$i -metadata date=2021 -metadata genre=Ambient -sample_fmt s16
done
ffmpeg -loglevel error -y -f lavfi -i "color=c=0x8844aa:s=300x300:d=1" -frames:v 1 "$out/basic/a1/cover.jpg"
for i in 1 2; do
    tone "$out/basic/a2/0$i.flac" $((500 * i)) 3 96000 1 -metadata title="Hi-Res $i" -metadata artist="Other Artist" \
        -metadata album_artist="Various Artists" -metadata album="Hi-Res Sampler" -metadata track=$i -sample_fmt s32 -bits_per_raw_sample 24
    tone "$out/basic/a3/0$i.mp3" $((700 * i)) 3 44100 2 -metadata title="Lossy $i" -metadata artist="MP3 Person" \
        -metadata album="Compressed" -metadata track=$i -codec:a libmp3lame -b:a 128k
done
tone "$out/basic/a4/01.flac" 440 40 48000 2 -metadata title="Long Tone" -metadata artist="Sync Test" -metadata album="Sync"
# long: one album of 90 s tones (playback that outlasts a test)
for i in 1 2 3; do
    tone "$out/long/alb/0$i.flac" $((300 * i)) 90 44100 1 -metadata title="Tone $i" -metadata artist="Test" \
        -metadata album="Long Tones" -metadata track=$i
done
# info: a well-known public album, for the online-info tests (MusicBrainz/Wikipedia)
for i in 1 2; do
    tone "$out/info/oos/0$i.flac" $((400 * i)) 20 44100 1 -metadata title="Track $i" -metadata artist="Muse" \
        -metadata album_artist="Muse" -metadata album="Origin of Symmetry" -metadata track=$i -metadata date=2001 \
        -metadata genre="Alternative Rock" -metadata REPLAYGAIN_ALBUM_GAIN="-7.50 dB" -metadata REPLAYGAIN_TRACK_GAIN="-7.10 dB"
done
# a short endless-looping MP3 for the fake radio station
tone "$out/radio.mp3" 523 20 44100 2 -codec:a libmp3lame -b:a 128k
touch "$out/.done"
