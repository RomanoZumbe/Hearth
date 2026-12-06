# Tags and genres

Tags are labels you put on albums, tracks and playlists: genres, moods, occasions, whatever
helps you find music. There is one shared list of tags, sorted into **categories**.

![The tags view](images/tags.png)

## Categories

- **Genre** and **Other** are built in.
- Add your own in Settings → Tags and genres, e.g. *Mood*, *Occasion* or *Decade*.
- A tag's name is unique within its category. Tags and categories can have colours.
- Every category is also a [search field](search.md): `mood:calm`, `occasion:party`.

## Genres fill themselves

The Genre category is filled from your music:

- **From the files:** the genre tags in your files, split on `;` and `/`, matched without
  regard to case.
- **From MusicBrainz:** albums whose files have no genre get the genres of their release group
  (by votes), or else the artist's (`online_genres`). Recordings and rips get them too.
- Albums carry their tracks' genres.

Your changes stick:

- **Renaming, moving, merging or deleting** a genre tag is remembered, so rescans and new
  lookups follow your choice.
- **Removing** a genre tag from one album or track is remembered for that item.

## Tagging

- The **tag chips** under an album's title, and the tag icon on track rows and playlists,
  open the tag editor: pick existing tags or type a new one.
- **Several tracks at once:** select them (check boxes, Shift-click for a range) and press
  **Tag** in the selection bar.
- Tags set on an album count for all its tracks in searches.

## The tags view

**Tags** shows every tag by category. Filter by category at the top, and sort A–Z or by most
used. **Manage** opens Settings → Tags and genres; **New tag** adds one.

## A tag's page

![A tag page](images/tag.png)

Each tag has a page with its albums, tracks and playlists, and **Play** / **Add to queue** for
all of them. Admins can give a tag:

- a **picture** (JPEG, PNG or WebP up to 10 MB, scaled to 1600 px) or an **icon**;
- a **description** (up to 10 000 characters);
- **links** (up to 10, http and https only), e.g. to a Wikipedia article.

## Settings → Tags and genres

Categories (add, rename, colour, icon) and every tag with where it comes from ("from genres",
"set by hand") and how many albums and tracks carry it. Edit renames, recolours or moves a tag
to another category, merges it into another, or deletes it.
