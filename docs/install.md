# Installing Hearth

The quickest way is **Docker**. Other ways:
- [build from source](getting-started.md);
- [the Raspberry Pi image](pi-image.md), for a Pi as a speaker or a server.

Prebuilt downloads and the Android app on GitHub releases are on the way (release plan).

## Docker

You need Docker with the Compose plugin on a Linux machine: a desktop, a home server, a NAS
that runs containers, or a Raspberry Pi 4/5. The image works on x86-64 and arm64 machines.

1. Make a folder for Hearth and put [`docker-compose.yml`](../docker-compose.yml) in it.
2. In that file, replace `/path/to/your/music` with your music folder.
3. Start it:
   ```sh
   docker compose up -d
   ```
4. Open `http://<that machine>:9330`. The **setup** asks for the rest: an admin account,
   your music folders, the server's name. `docker compose logs hearth` shows the exact
   address.

### What the compose file sets up

| Part | Why |
|---|---|
| `network_mode: host` | Hearth finds speakers on your network (mDNS, SSDP, UDP broadcast), Sonos speakers fetch their stream from it, and bridges find it by broadcast. All of that needs the host's network; with port mapping only, the web app works but most speakers don't. |
| `./data:/data` | Everything Hearth keeps: database, covers, settings, accounts, plugins, themes made in the app, HTTPS certificates. Back up this folder. |
| `/path/to/your/music:/music:ro` | Your music, read-only. Subfolders are fine. More folders: mount each one below `/music` (e.g. `/mnt/nas:/music/nas:ro`) and add it in Settings → Library. |
| `TZ` | Your time zone, for alarms, quiet hours and the history. |

Hearth runs as an unprivileged user (`hearth`, uid 1000) inside the container. On its first
start it takes over `./data`, so you don't need to change owners on the host. With `user:` in
the compose file it runs as that user instead, and `./data` must then be writable by them.

### Options

Set them under `environment:`. Any [config key](configuration.md) works as `HEARTH_<KEY>`.

| Variable | Default in the image | |
|---|---|---|
| `HEARTH_NAME` | `Hearth` | The server's name (the setup can set it too). |
| `HEARTH_PORT` | `9330` | The web app's port. |
| `HEARTH_HTTPS_LISTEN` | – | e.g. `0.0.0.0:9443`: https for phones, this browser as a speaker, the Spotify login. |
| `HEARTH_MUSIC` | `/music` | Music folders inside the container, `:`-separated. |
| `HEARTH_BROWSE_ROOTS` | `/music` | What the setup's folder browser may show. |
| `HEARTH_DATA` | `/data` | The data folder. |

A `hearth.toml` in `./data` is read as well, if you prefer a file.

### Sound cards, CD drives

To use the machine's own sound cards as speakers, or a CD drive for
[ripping](recording-and-ripping.md#ripping-cds), pass them in:
```yaml
    devices:
      - /dev/snd
      - /dev/sr0
```
The image adjusts its groups to the devices' owners at start.

### A bridge in Docker

On another Linux machine with Docker, its sound cards can become Hearth speakers with the
bridge image. It finds the server by itself on the same network. See the commented
`hearth-bridge` service in `docker-compose.yml`, and [bridges](bridges.md) for its options
(`--name`, `--device`, …). A Raspberry Pi is easier with the [Pi image](pi-image.md).

### Updating

```sh
docker compose pull
docker compose up -d
```
Your data stays in `./data`. The plugins that come with Hearth are updated in
`./data/plugins` at each start; plugins you added yourself are left alone.

### Building the image yourself

From a clone of the repository:
```sh
docker build -t hearth .                          # the server
docker build -t hearth-bridge --target bridge .   # the bridge
docker buildx build --platform linux/amd64,linux/arm64 -t you/hearth .   # both architectures
```
The build compiles everything inside the container, so nothing is installed on your machine.
For arm64 it cross-compiles on the build machine. `tools/docker_smoke.sh` builds the image and
checks it: it starts, scans test music, lists its plugins, logs no errors and is healthy.

### Limits

- **Spotify devices** need a browser with Widevine, which the image doesn't contain. Run Hearth
  outside Docker for those, at least for now.
- **The rotary knob's firmware** is only bundled when it was built before the image. Updating
  the knob from the image's knob plugin needs that build (see [the knob](knob.md)).
