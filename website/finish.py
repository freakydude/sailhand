#!/usr/bin/env python3
"""Adds to the built pages what mdBook leaves out: a description and a canonical address per page, preview data for links,
image sizes, a skip link, and for search engines and language models a sitemap, robots.txt, llms.txt and the Markdown
sources beside the pages.

Usage: finish.py <docs folder> <public folder> <address of the site>
"""

import html
import re
import shutil
import struct
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

DESCRIPTION_LENGTH = 160

# What mdBook's page frame lacks for screen readers and keyboards.
FRAME_FIXES = {
    '<div id="mdbook-menu-bar"': '<div role="navigation" aria-label="Tools" id="mdbook-menu-bar"',
    '<div id="mdbook-search-wrapper"': '<div role="search" id="mdbook-search-wrapper"',
    '<meta name="theme-color" content="#ffffff">': '<meta name="theme-color" content="#121417">',
    "<body>": '<body>\n<a class="skip" href="#mdbook-content">Skip to content</a>',
}


def plain(markdown: str) -> str:
    """Markdown of one paragraph as plain text."""
    text = re.sub(r"!?\[([^\]]*)\]\([^)]*\)", r"\1", markdown)
    return " ".join(re.sub(r"[*`]", "", text).split())


def first_paragraph(markdown: str) -> str:
    """The first paragraph of text below the title; pictures, lists, tables and headings do not count."""
    for block in markdown.split("\n\n")[1:]:
        if re.match(r"[\w\[*`]", block):
            return plain(block)
    return ""


def shorten(text: str) -> str:
    """Whole sentences as far as they fit, else whole words."""
    if len(text) <= DESCRIPTION_LENGTH:
        return text
    cut = text[:DESCRIPTION_LENGTH]
    sentence = cut.rfind(". ")
    return cut[: sentence + 1] if sentence > 60 else cut[: cut.rfind(" ")] + " …"


def png_size(path: Path) -> tuple[int, int]:
    return struct.unpack(">II", path.read_bytes()[16:24])


def add_smaller_copies(screenshots: Path) -> None:
    """The same pixels as WebP beside each PNG, a quarter of the size."""
    encoder = shutil.which("cwebp")
    if encoder is None:
        print("cwebp not found (package webp or libwebp-utils): the pages keep the larger PNG files", file=sys.stderr)
        return

    def encode(picture: Path) -> None:
        subprocess.run([encoder, "-quiet", "-lossless", picture, "-o", picture.with_suffix(".webp")], check=True)

    with ThreadPoolExecutor() as pool:
        list(pool.map(encode, screenshots.glob("*.png")))


def smallest(folder: Path, picture: str) -> str:
    copy = Path(picture).with_suffix(".webp")
    return copy.as_posix() if (folder / copy).exists() else picture


def with_image_sizes(page: str, folder: Path) -> str:
    """Sizes keep the text from jumping while pictures load; all but the first picture load when they come into view."""
    seen = 0

    def replace(match: re.Match) -> str:
        nonlocal seen
        seen += 1
        width, height = png_size(folder / match[1])
        loading = ' fetchpriority="high"' if seen == 1 else ' loading="lazy"'
        return f'<img src="{smallest(folder, match[1])}" width="{width}" height="{height}"{loading}'

    return re.sub(r'<img src="(screenshots/[^"]+\.png)"', replace, page)


def with_frame_fixes(page: str) -> str:
    for old, new in FRAME_FIXES.items():
        # Fails when a new mdBook changes its frame, instead of losing the fix unnoticed.
        assert page.count(old) == 1, f"mdBook's page frame has changed: {old}"
        page = page.replace(old, new)
    # The menu button is a label, which no keyboard reaches; docs.js lets the button switch the same checkbox.
    page, buttons = re.subn(
        r'<label id="mdbook-sidebar-toggle"(.*?) for="mdbook-sidebar-toggle-anchor"(.*?)</label>',
        r'<button type="button" id="mdbook-sidebar-toggle"\1\2</button>',
        page,
        flags=re.DOTALL,
    )
    assert buttons == 1, "mdBook's menu button has changed"
    return page


def head_tags(address: str, title: str, description: str, picture: str) -> str:
    quoted_title, quoted_description = html.escape(title), html.escape(description)
    return (
        f'<meta name="description" content="{quoted_description}">\n'
        f'<link rel="canonical" href="{address}">\n'
        f'<meta property="og:type" content="website">\n'
        f'<meta property="og:site_name" content="Sailhand">\n'
        f'<meta property="og:title" content="{quoted_title}">\n'
        f'<meta property="og:description" content="{quoted_description}">\n'
        f'<meta property="og:url" content="{address}">\n'
        f'<meta property="og:image" content="{picture}">\n'
        f'<meta name="twitter:card" content="summary_large_image">\n'
    )


def finish_docs(docs: Path, public: Path, site: str) -> list[tuple[str, str, str]]:
    """Completes the documentation pages; returns name, title and description of each in the order of the summary."""
    pages = []
    for title, name in re.findall(r"\[([^\]]+)\]\(([\w-]+)\.md\)", (docs / "SUMMARY.md").read_text()):
        source = docs / f"{name}.md"
        description = shorten(first_paragraph(source.read_text()))
        file_name = "index" if name == "README" else name
        path = public / "docs" / f"{file_name}.html"
        address = f"{site}/docs/" + ("" if file_name == "index" else f"{file_name}.html")
        tags = head_tags(address, f"{title} - Sailhand", description, f"{site}/docs/screenshots/print.png")
        tags += f'<link rel="alternate" type="text/markdown" href="{file_name}.md">\n'
        page = path.read_text()
        page = re.sub(r'<meta name="description"[^>]*>', lambda _: tags, page, count=1)
        page = with_frame_fixes(page)
        path.write_text(with_image_sizes(page, public / "docs"))
        shutil.copy(source, public / "docs" / f"{file_name}.md")
        pages.append((file_name, title, description))
    return pages


def finish_start_page(public: Path, site: str) -> str:
    path = public / "index.html"
    page = path.read_text()
    title = re.search(r"<title>(.*?)</title>", page)[1]
    description = html.unescape(re.search(r'<meta name="description" content="([^"]*)">', page)[1])
    tags = head_tags(f"{site}/", html.unescape(title), description, f"{site}/docs/screenshots/print.png")
    page = re.sub(r'<meta name="description"[^>]*>\n', lambda _: tags, page, count=1)
    # The pictures of the start page: the first one and those its script puts in place.
    if smallest(public, "docs/screenshots/print.png").endswith(".webp"):
        page = page.replace('src="docs/screenshots/print.png"', 'src="docs/screenshots/print.webp"')
        page = page.replace("${button.dataset.shot}.png", "${button.dataset.shot}.webp")
    path.write_text(page)
    not_found = public / "404.html"
    not_found.write_text(not_found.read_text().replace("<head>", f'<head>\n  <base href="{site}/">', 1))
    return description


def write_indexes(public: Path, site: str, description: str, pages: list[tuple[str, str, str]]) -> None:
    addresses = [f"{site}/"] + [f"{site}/docs/" + ("" if name == "index" else f"{name}.html") for name, _, _ in pages]
    entries = "".join(f"  <url><loc>{address}</loc></url>\n" for address in addresses)
    (public / "sitemap.xml").write_text(
        '<?xml version="1.0" encoding="UTF-8"?>\n'
        f'<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">\n{entries}</urlset>\n'
    )
    # Read by crawlers only at the top of a domain, so it takes effect once the site has a domain of its own.
    (public / "robots.txt").write_text(f"User-agent: *\nAllow: /\n\nSitemap: {site}/sitemap.xml\n")
    links = "".join(f"- [{title}]({site}/docs/{name}.md): {text}\n" for name, title, text in pages)
    (public / "llms.txt").write_text(f"# Sailhand\n\n> {description}\n\n## Documentation\n\n{links}")


def main() -> None:
    docs, public = Path(sys.argv[1]), Path(sys.argv[2])
    # GitHub reports the address with http while its own HTTPS setting is off.
    site = re.sub(r"^http:", "https:", sys.argv[3]).rstrip("/")
    add_smaller_copies(public / "docs" / "screenshots")
    pages = finish_docs(docs, public, site)
    description = finish_start_page(public, site)
    write_indexes(public, site, description, pages)


if __name__ == "__main__":
    main()
