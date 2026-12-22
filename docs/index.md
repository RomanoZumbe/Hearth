---
title: Your music, in every room
hide:
  - navigation
  - toc
---

<div class="hero" markdown>
<div markdown>

# Your music, in every room

<p class="lead">Hearth is a music server for the library you own. It plays in every room, on many kinds
of speakers at once and in sync, controlled from a web app on any phone, tablet or computer.
It runs on your own Linux machine, with no cloud account and no subscription.</p>

[Get started](getting-started.md){ .md-button .md-button--primary }
[Install with Docker](install.md#docker){ .md-button }
[Releases](https://github.com/RomanoZumbe/Hearth/releases){ .md-button }

</div>

![Hearth's album view](images/albums.png)

</div>

<div class="grid cards" markdown>

-   **Zones and grouping**

    ---

    Every speaker is a zone. Group any of them and they play in sample-accurate sync; move the
    music from room to room. [Zones](zones.md)

-   **Many kinds of speakers**

    ---

    Sound cards (bit-perfect), other Linux machines and Raspberry Pis, Sonos (S1 and S2,
    stereo pairs), UPnP, MPD, Google Cast, Snapcast, Home Assistant players, Android phones and
    browsers, mixed in one group.
    [Speakers](speakers.md)

-   **Sound you can see**

    ---

    A signal path from file to speaker, ReplayGain, parametric EQ per speaker and per album,
    a live spectrum, VU meters, Milkdrop, a head-tracked 3D Now Playing (Parallax), and room correction with a microphone (experimental).
    [Playback](playback.md) · [EQ](eq.md)

-   **Search that understands you**

    ---

    `genre:jazz year:1955..1965 is:hires -tag:christmas`, or a filter builder that writes the
    query for you. [Search](search.md)

-   **Records, CDs and line ins**

    ---

    Turntables, line ins and any computer's system audio play in any zone with the track
    recognised; record them and cut the recording into tracks, or rip CDs checked against
    AccurateRip. [Inputs](inputs.md)

-   **For everyone at home**

    ---

    Accounts and roles, PINs for shared screens, FreeIPA login with single sign-on, party mode
    with fair requests, quiet hours per speaker, listening together. [Users](users.md)

-   **Make it yours**

    ---

    About 30 themes, a theme editor, layouts, icon sets, plugins in WebAssembly with
    permissions an admin approves. [Appearance](appearance.md) · [Plugins](plugins.md)

-   **Fits your home**

    ---

    Home Assistant players and announcements, a Raspberry Pi image with a touch screen and a
    knob, AI assistants through MCP if you want them. [Home Assistant](home-assistant.md)

</div>

## A look around

<div class="shots" markdown>
<figure markdown>
![Now Playing](images/now-playing.png)
<figcaption>Now Playing with a spectrum, waveform seek bar and VU meters</figcaption>
</figure>
<figure markdown>
![Zones](images/zones.png)
<figcaption>Zones, groups and volumes</figcaption>
</figure>
<figure markdown>
![An album](images/album.png)
<figcaption>An album page</figcaption>
</figure>
<figure markdown>
![Signal path](images/signal-path.png)
<figcaption>The signal path, from file to speaker</figcaption>
</figure>
<figure markdown>
![Recording editor](images/recording-editor.png)
<figcaption>Cutting a record side into tracks</figcaption>
</figure>
<figure markdown>
![History](images/history-overview.png)
<figcaption>History and reports</figcaption>
</figure>
</div>

## Running in five minutes

On any Linux machine with Docker (x86-64 or arm64, a Raspberry Pi 4/5 or a NAS that runs
containers):

1. Make a folder for Hearth and put
   [`docker-compose.yml`](https://github.com/RomanoZumbe/Hearth/blob/main/docker-compose.yml) in it.
2. In that file, replace `/path/to/your/music` with your music folder.
3. Start it:

    ```sh
    docker compose up -d
    ```

4. Open `http://<that machine>:9330`. The setup asks for an admin account, your music folders
   and the server's name, then Hearth scans your music and finds the speakers on your network.

Release archives, the Raspberry Pi image, the Android app and the Home Assistant integration
are on the [releases page](https://github.com/RomanoZumbe/Hearth/releases), with checksums.
[Installing](install.md) covers every way.
