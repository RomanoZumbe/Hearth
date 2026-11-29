"""Hearth's library in Home Assistant's media browser.

Ids are `hearth://<kind>/<id>`: album, artist, track, playlist, tag, radio (station uuid),
input, search (a query in Hearth's search syntax), foryouplugin (`<plugin>/<item>`: a
plugin's mix, smart playlist or radio on For you). Long lists (albums, artists) are split by
first letter so the browser stays quick. Home Assistant's own media sources are listed too.
"""

from __future__ import annotations

from typing import TYPE_CHECKING, Any

from homeassistant.components import media_source
from homeassistant.components.media_player import BrowseError, BrowseMedia, MediaClass, MediaType
from homeassistant.core import HomeAssistant

from .api import HearthError
from .const import URI_SCHEME

if TYPE_CHECKING:
    from .media_player import HearthSpeaker

# Lists longer than this are split by first letter.
PAGE = 200

SECTIONS = [
    ("albums", "Albums", MediaClass.ALBUM),
    ("artists", "Artists", MediaClass.ARTIST),
    ("playlists", "Playlists", MediaClass.PLAYLIST),
    ("tags", "Tags", MediaClass.GENRE),
    ("radio", "Radio", MediaClass.CHANNEL),
    ("inputs", "Live inputs", MediaClass.CHANNEL),
    ("favorites", "Favourites", MediaClass.DIRECTORY),
    ("foryou", "For you", MediaClass.DIRECTORY),
]


def parse_id(media_id: str) -> tuple[str, str]:
    """`hearth://album/12` → ("album", "12"); `hearth://albums/letter/A` → ("albums", "letter/A")."""
    rest = media_id[len(URI_SCHEME) :] if media_id.startswith(URI_SCHEME) else media_id
    kind, _, ident = rest.partition("/")
    return kind, ident


def _uri(kind: str, ident: Any = "") -> str:
    return f"{URI_SCHEME}{kind}/{ident}" if ident != "" else f"{URI_SCHEME}{kind}"


def _letter(name: str) -> str:
    c = (name or "#").strip()[:1].upper()
    return c if c.isalpha() else "#"


def _dir(kind: str, ident: Any, title: str, cls: MediaClass = MediaClass.DIRECTORY, children_cls: MediaClass | None = None, thumb: str | None = None, playable: bool = False) -> BrowseMedia:
    return BrowseMedia(
        media_class=cls,
        media_content_id=_uri(kind, ident),
        media_content_type=kind,
        title=title,
        can_play=playable,
        can_expand=True,
        children_media_class=children_cls,
        thumbnail=thumb,
    )


def _item(kind: str, ident: Any, title: str, cls: MediaClass, thumb: str | None = None, content_type: str = MediaType.MUSIC) -> BrowseMedia:
    return BrowseMedia(media_class=cls, media_content_id=_uri(kind, ident), media_content_type=content_type, title=title, can_play=True, can_expand=False, thumbnail=thumb)


class _Builder:
    def __init__(self, hass: HomeAssistant, player: HearthSpeaker) -> None:
        self.hass = hass
        self.player = player
        self.client = player.coordinator.client

    def thumb(self, kind: str, ident: Any) -> str:
        return self.player.get_browse_image_url(kind, str(ident))

    async def plugin_rows(self) -> list[dict[str, Any]]:
        """Rows plugins add to For you (none when plugins are off or none adds rows)."""
        try:
            r = await self.client.get("/api/foryou/plugins")
        except HearthError:
            return []
        return [row for row in (r or {}).get("rows", []) if row.get("items")]

    def plugin_item(self, plugin: str, it: dict[str, Any]) -> BrowseMedia:
        """A mix, smart playlist or radio from a plugin: played whole (`hearth://foryouplugin/<plugin>/<item>`)."""
        covers = it.get("covers") or []
        thumb = self.thumb("album", covers[0]) if covers else None
        title = f"{it['title']} – {it['subtitle']}" if it.get("subtitle") else it["title"]
        return _item("foryouplugin", f"{plugin}/{it['id']}", title, MediaClass.PLAYLIST, thumb, MediaType.PLAYLIST)

    def album(self, a: dict[str, Any]) -> BrowseMedia:
        title = f"{a['title']} – {a['artist']}" if a.get("artist") else a["title"]
        return _dir("album", a["id"], title, MediaClass.ALBUM, MediaClass.TRACK, self.thumb("album", a["id"]), playable=True)

    def artist(self, a: dict[str, Any]) -> BrowseMedia:
        return _dir("artist", a["id"], a["name"], MediaClass.ARTIST, MediaClass.ALBUM, playable=True)

    def track(self, t: dict[str, Any]) -> BrowseMedia:
        t = t.get("track", t)
        title = f"{t.get('title', '')} – {t['artist']}" if t.get("artist") else t.get("title", "")
        thumb = self.thumb("album", t["album_id"]) if t.get("album_id") else None
        return _item("track", t["id"], title, MediaClass.TRACK, thumb)

    def playlist(self, p: dict[str, Any]) -> BrowseMedia:
        return _dir("playlist", p["id"], p["name"], MediaClass.PLAYLIST, MediaClass.TRACK, playable=True)

    def tag(self, t: dict[str, Any]) -> BrowseMedia:
        return _dir("tag", t["id"], t["name"], MediaClass.GENRE, MediaClass.ALBUM, playable=True)

    def lettered(self, kind: str, title: str, items: list[dict[str, Any]], name_key: str, make, cls: MediaClass, letter: str | None) -> BrowseMedia:
        """A long list split by first letter; a short one (or one letter) as it is."""
        node = _dir(kind, f"letter/{letter}" if letter else "", f"{title}: {letter}" if letter else title, MediaClass.DIRECTORY, cls)
        if letter:
            items = [i for i in items if _letter(i.get(name_key, "")) == letter]
        if letter or len(items) <= PAGE:
            node.children = [make(i) for i in items]
        else:
            letters = sorted({_letter(i.get(name_key, "")) for i in items}, key=lambda c: (c == "#", c))
            node.children = [_dir(kind, f"letter/{c}", c, MediaClass.DIRECTORY, cls) for c in letters]
        return node

    async def build(self, kind: str, ident: str) -> BrowseMedia:
        c = self.client
        if kind == "albums":
            letter = ident.removeprefix("letter/") or None
            return self.lettered("albums", "Albums", await c.get("/api/albums"), "title", self.album, MediaClass.ALBUM, letter)
        if kind == "artists":
            letter = ident.removeprefix("letter/") or None
            return self.lettered("artists", "Artists", await c.get("/api/artists"), "name", self.artist, MediaClass.ARTIST, letter)
        if kind == "album":
            r = await c.get(f"/api/albums/{int(ident)}")
            node = self.album(r["album"])
            node.children = [self.track(t) for t in r["tracks"]]
            return node
        if kind == "artist":
            r = await c.get(f"/api/artists/{int(ident)}")
            node = self.artist(r)
            node.children = [self.album(a) for a in await c.get("/api/albums", artist_id=int(ident))]
            return node
        if kind == "playlists":
            node = _dir("playlists", "", "Playlists", MediaClass.DIRECTORY, MediaClass.PLAYLIST)
            node.children = [self.playlist(p) for p in await c.get("/api/playlists")]
            return node
        if kind == "playlist":
            r = await c.get(f"/api/playlists/{int(ident)}")
            node = self.playlist(r["playlist"])
            node.children = [self.track(t) for t in r["tracks"]]
            return node
        if kind == "tags":
            node = _dir("tags", "", "Tags", MediaClass.DIRECTORY, MediaClass.GENRE)
            node.children = [self.tag(t) for t in await c.get("/api/tags") if t.get("albums") or t.get("tracks") or t.get("playlists")]
            return node
        if kind == "tag":
            r = await c.get(f"/api/tags/{int(ident)}")
            node = self.tag(r["tag"])
            node.children = [self.album(a) for a in r.get("albums", [])] + [self.playlist(p) for p in r.get("playlists", [])] + [self.track(t) for t in r.get("tracks", [])]
            return node
        if kind == "radio":
            await self.player.coordinator.refresh_sources()
            node = _dir("radio", "", "Radio", MediaClass.DIRECTORY, MediaClass.CHANNEL)
            node.children = [_item("radio", s["uuid"], s["name"], MediaClass.CHANNEL, s.get("favicon"), MediaType.CHANNEL) for s in self.player.coordinator.data.stations]
            return node
        if kind == "inputs":
            node = _dir("inputs", "", "Live inputs", MediaClass.DIRECTORY, MediaClass.CHANNEL)
            node.children = [_item("input", i["id"], i["name"], MediaClass.CHANNEL, None, MediaType.CHANNEL) for i in self.player.coordinator.data.inputs]
            return node
        if kind == "favorites":
            r = await c.get("/api/favorites")
            node = _dir("favorites", "", "Favourites", MediaClass.DIRECTORY)
            node.children = [self.album(a) for a in r.get("albums", [])] + [self.artist(a) for a in r.get("artists", [])] + [self.track(t) for t in r.get("tracks", [])]
            return node
        if kind == "foryou":
            r = await c.get("/api/foryou")
            node = _dir("foryou", "", "For you", MediaClass.DIRECTORY, MediaClass.DIRECTORY)
            node.children = []
            for key, title in (("recent", "Recently added"), ("lately", "Played lately"), ("like", "You might like"), ("new", "New to you")):
                if r.get(key):
                    node.children.append(_dir("foryou", key, title, MediaClass.DIRECTORY, MediaClass.ALBUM))
            # plugins' rows (mixes, smart playlists, radio): `plugin:<plugin>:<row>`
            rows = await self.plugin_rows()
            for row in rows:
                node.children.append(_dir("foryou", f"plugin:{row['plugin']}:{row['id']}", row["title"], MediaClass.DIRECTORY, MediaClass.PLAYLIST))
            if ident.startswith("plugin:"):
                _, plugin, row_id = ident.split(":", 2)
                row = next((x for x in rows if x["plugin"] == plugin and x["id"] == row_id), None)
                if row is None:
                    raise BrowseError("that row isn't on For you any more")
                sub = _dir("foryou", ident, row["title"], MediaClass.DIRECTORY, MediaClass.PLAYLIST)
                sub.children = [self.plugin_item(plugin, it) for it in row.get("items", [])]
                return sub
            if ident:
                sub = _dir("foryou", ident, dict((("recent", "Recently added"), ("lately", "Played lately"), ("like", "You might like"), ("new", "New to you"))).get(ident, ident), MediaClass.DIRECTORY, MediaClass.ALBUM)
                sub.children = [self.album(a) for a in r.get(ident, [])]
                return sub
            return node
        raise BrowseError(f"Hearth has nothing at {kind}/{ident}")


async def async_browse(hass: HomeAssistant, player: HearthSpeaker, content_type: str | None, content_id: str | None) -> BrowseMedia:
    if content_id and media_source.is_media_source_id(content_id):
        return await media_source.async_browse_media(hass, content_id, content_filter=lambda item: item.media_content_type.startswith("audio/"))
    builder = _Builder(hass, player)
    if not content_id or content_id in (URI_SCHEME, URI_SCHEME.rstrip("/")):
        root = BrowseMedia(media_class=MediaClass.DIRECTORY, media_content_id=URI_SCHEME, media_content_type="hearth", title="Hearth", can_play=False, can_expand=True, children_media_class=MediaClass.DIRECTORY)
        root.children = [_dir(kind, "", title, MediaClass.DIRECTORY, cls) for kind, title, cls in SECTIONS]
        if "media_source" in hass.config.components:
            try:
                root.children.append(await media_source.async_browse_media(hass, None, content_filter=lambda item: item.media_content_type.startswith("audio/")))
            except BrowseError:
                pass
        return root
    kind, ident = parse_id(content_id)
    try:
        return await builder.build(kind, ident)
    except HearthError as err:
        raise BrowseError(f"Hearth: {err}") from err
    except (KeyError, ValueError) as err:
        raise BrowseError(f"Hearth has nothing at {content_id}") from err
