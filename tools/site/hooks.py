"""MkDocs hooks for the project website (mkdocs.yml).

- docs/README.md, the overview when browsing the repository, becomes the site page
  overview.md (the site's front page is docs/index.md).
- docs/plugins.md is served at /using-plugins/ (docs/plugins/README.md has /plugins/).
- Links that leave docs/ (../docker-compose.yml, ../../crates/hearth-plugin, ../plan/) point at
  the files on GitHub, so they work on the site as they do in the repository.
"""
import posixpath
import re

from mkdocs.structure.files import File

REPO = "https://github.com/RomanoZumbe/Hearth"
BRANCH = "main"
LINK = re.compile(r"(!?\[[^\]]*\]\()([^)\s]+)((?:\s+\"[^\"]*\")?\))")


def on_files(files, config):
    # excluded from the site by exclude_docs, so read from disk
    with open(posixpath.join(config["docs_dir"], "README.md"), encoding="utf-8") as f:
        files.append(File.generated(config, "overview.md", content=f.read()))
    # plugins.md and plugins/README.md would both be /plugins/ (the second silently wins):
    # using plugins gets its own address, writing them keeps /plugins/
    using = files.get_file_from_path("plugins.md")
    if using is not None:
        using.dest_uri = "using-plugins/index.html"
    return files


def _rewrite(page_dir, target):
    if re.match(r"^[a-z][a-z0-9+.-]*:", target, re.I) or target.startswith(("#", "/")):
        return target
    path, _, anchor = target.partition("#")
    if not path:
        return target
    joined = posixpath.normpath(posixpath.join(page_dir, path))
    if joined == "README.md":  # the overview (docs/README.md) is overview.md on the site
        rel = posixpath.relpath("overview.md", page_dir or ".")
        return rel + ("#" + anchor if anchor else "")
    if not joined.startswith("../"):
        return target
    repo_path = joined[len("../"):].rstrip("/")
    last = repo_path.rsplit("/", 1)[-1]
    kind = "tree" if path.endswith("/") or "." not in last else "blob"
    return f"{REPO}/{kind}/{BRANCH}/{repo_path}" + ("#" + anchor if anchor else "")


def on_page_markdown(markdown, page, config, files):
    page_dir = posixpath.dirname(page.file.src_uri)
    out, in_code = [], False
    for line in markdown.split("\n"):
        if line.lstrip().startswith(("```", "~~~")):
            in_code = not in_code
        if not in_code:
            line = LINK.sub(lambda m: m.group(1) + _rewrite(page_dir, m.group(2)) + m.group(3), line)
        out.append(line)
    return "\n".join(out)
