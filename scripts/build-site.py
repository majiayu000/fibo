"""Build the public website into a directory: docs/site as it is, plus zh/index.html and sitemap dates.

The Chinese home page is made from docs/site/index.html and the word list in docs/site/i18n.js, so the
two pages cannot drift apart and the Chinese one is real HTML at its own address (a search engine never
presses the language button). Preview: python3 scripts/build-site.py <dir> && python3 -m http.server -d <dir>
"""

import html
import json
import re
import shutil
import sys
from html.parser import HTMLParser
from pathlib import Path

SITE = Path(__file__).resolve().parent.parent / "docs" / "site"
# The same rules extra.js uses for text its scripts write.
TRANSLATED = {"h1", "h2", "h3", "h4", "p", "a", "button", "summary", "li", "small", "span", "output"}
INLINE = {"em", "b", "i", "code", "br", "kbd", "span", "strong", "small", "u"}
VOID = {"area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "source", "track", "wbr"}
ZH_TITLE = "Fibo：在 Mac 上同时跑很多个 Coding Agent"
ZH_DESCRIPTION = "Fibo 是开源的原生 macOS 工作台：Claude Code、Codex 等 Coding Agent 在真终端里并排跑，一个地方看清谁在等你、谁在跑、谁做完了。"


class Node:
    def __init__(self, tag, attrs, start, inner):
        self.tag, self.attrs, self.start, self.inner = tag, dict(attrs), start, inner
        self.end = inner  # where the content ends
        self.kids = []  # Node, or (start, end, text)

    def text(self):
        return "".join(k.text() if isinstance(k, Node) else k[2] for k in self.kids)


class Tree(HTMLParser):
    """Elements with their offsets in the source, so that a translation touches nothing else."""

    def __init__(self, source):
        super().__init__(convert_charrefs=False)
        self.source, self.lines = source, [0]
        for line in source.splitlines(keepends=True):
            self.lines.append(self.lines[-1] + len(line))
        self.root = Node("", {}, 0, 0)
        self.open = [self.root]
        self.feed(source)
        self.close()

    def at(self):
        line, column = self.getpos()
        return self.lines[line - 1] + column

    def handle_starttag(self, tag, attrs):
        start = self.at()
        node = Node(tag, attrs, start, start + len(self.get_starttag_text()))
        self.open[-1].kids.append(node)
        if tag not in VOID:
            self.open.append(node)

    def handle_startendtag(self, tag, attrs):
        start = self.at()
        self.open[-1].kids.append(Node(tag, attrs, start, start + len(self.get_starttag_text())))

    def handle_endtag(self, tag):
        for depth in range(len(self.open) - 1, 0, -1):
            if self.open[depth].tag == tag:
                self.open[depth].end = self.at()
                del self.open[depth:]
                return

    def handle_data(self, data):
        self.open[-1].kids.append((self.at(), self.at() + len(data), data))

    def handle_entityref(self, name):
        self.handle_reference(f"&{name}")

    def handle_charref(self, name):
        self.handle_reference(f"&#{name}")

    def handle_reference(self, raw):
        start = self.at()
        end = start + len(raw) + (self.source[start + len(raw)] == ";")
        self.open[-1].kids.append((start, end, html.unescape(self.source[start:end])))


def words(source):
    return json.loads(source.split("=", 1)[1].strip().rstrip(";"))


def finder(entries):
    exact = dict(entries)

    def find(key):
        if key in exact:
            return exact[key]
        starts = [(len(en), zh) for en, zh in entries if len(en) >= 24 and key.startswith(en)]
        return max(starts)[1] if starts else None

    return find


def once(source, old, new):
    if source.count(old) != 1:
        raise SystemExit(f"index.html: expected exactly one {old!r}, found {source.count(old)}")
    return source.replace(old, new)


def chinese(source, entries):
    find, edits, left = finder(entries), [], []

    def attributes(node):
        head = source[node.start : node.inner]
        new = head
        for name in ("alt", "aria-label"):
            zh = find(node.attrs.get(name) or "")
            if zh:
                new = new.replace(f'{name}="{html.escape(node.attrs[name])}"', f'{name}="{html.escape(zh)}"')
        for name in ("href", "src", "poster"):
            value = node.attrs.get(name) or ""
            if value and not re.match(r"[a-z]+:|[#/]", value):
                new = new.replace(f'{name}="{value}"', f'{name}="../{value}"')
        if new != head:
            edits.append((node.start, node.inner, new))

    def walk(node):
        attributes(node)
        if node.tag in {"svg", "script", "style", "head"} or "data-noi18n" in node.attrs:
            return [attributes(k) for k in node.kids if isinstance(k, Node) and node.tag == "head"]
        kids = [k for k in node.kids if isinstance(k, Node)]
        if node.tag in TRANSLATED:
            key = " ".join(node.text().split())
            zh = find(key)
            if zh is not None and all(k.tag in INLINE for k in kids):
                edits.append((node.inner, node.end, zh))
                return None
            texts = [k for k in node.kids if not isinstance(k, Node) and k[2].strip()]
            if zh is not None and len(texts) == 1:
                edits.append((texts[0][0], texts[0][1], re.sub(r"<[^>]+>", "", zh)))
            elif not kids and len(re.findall(r"[A-Za-z]{2,}", key)) >= 3 and not re.search(r"[\u4e00-\u9fff]", key):
                left.append(key)
        for kid in kids:
            walk(kid)
        return None

    walk(Tree(source).root)
    for start, end, new in sorted(edits, reverse=True):
        source = source[:start] + new + source[end:]

    source = once(source, '<html lang="en">', '<html lang="zh-CN" data-base="../">')
    source = re.sub(r"<title>.*?</title>", f"<title>{ZH_TITLE}</title>", source, count=1)
    for name in ('name="description"', 'property="og:description"', 'name="twitter:description"'):
        source = re.sub(rf'(<meta {name} content=")[^"]*', rf"\g<1>{ZH_DESCRIPTION}", source, count=1)
    for name in ('property="og:title"', 'name="twitter:title"'):
        source = re.sub(rf'(<meta {name} content=")[^"]*', rf"\g<1>{ZH_TITLE}", source, count=1)
    source = once(source, '<link rel="canonical" href="https://fibo.page/">', '<link rel="canonical" href="https://fibo.page/zh/">')
    source = once(source, '<meta property="og:url" content="https://fibo.page/">', '<meta property="og:url" content="https://fibo.page/zh/">')
    source = once(source, '<meta property="og:locale" content="en_US">', '<meta property="og:locale" content="zh_CN">')
    # Only the English page sends a reader who chose Chinese earlier over here.
    source, removed = re.subn(r"<script data-to-zh>.*?</script>\n", "", source, flags=re.S)
    source, button = re.subn(
        r'<a ([^>]*)id="langbtn"[^>]*>.*?</a>',
        r'<a \1id="langbtn" href="../" hreflang="en" lang="en" aria-label="Switch to English">EN</a>',
        source,
    )
    if (removed, button) != (1, 1):
        raise SystemExit("index.html: the language redirect or the language link is missing")

    def ld(match):
        data = json.loads(match.group(1))
        data.update(description=ZH_DESCRIPTION, inLanguage="zh-CN")
        return f'<script type="application/ld+json">{json.dumps(data, ensure_ascii=False)}</script>'

    source = re.sub(r'<script type="application/ld\+json">(.*?)</script>', ld, source, flags=re.S)
    # Posts: the Chinese one is zh.html beside the English one, with its own cover.
    source = re.sub(r'href="\.\./(blog/(?:[\w-]+/)?)"', r'href="../\1zh.html"', source)
    source = source.replace("00-cover-en.webp", "00-cover.webp").replace("stamp-en.webp", "stamp-zh.webp")
    return source, left


def dated(sitemap, site):
    """Give each post the date it carries itself. Pages without one get none rather than a guess."""

    def entry(match):
        page = site / match.group(1).removeprefix("https://fibo.page/")
        page = page / "index.html" if page.is_dir() else page
        found = re.search(r'"dateModified": ?"([^"]+)"', page.read_text(encoding="utf-8"))
        return f"<loc>{match.group(1)}</loc>" + (f"<lastmod>{found.group(1)}</lastmod>" if found else "")

    return re.sub(r"<loc>(.*?)</loc>", entry, sitemap)


def build(out):
    shutil.copytree(SITE, out, dirs_exist_ok=True, ignore=shutil.ignore_patterns(".DS_Store"))
    page, left = chinese((SITE / "index.html").read_text(encoding="utf-8"), words((SITE / "i18n.js").read_text(encoding="utf-8")))
    (out / "zh").mkdir(exist_ok=True)
    (out / "zh" / "index.html").write_text(page, encoding="utf-8")
    sitemap = out / "sitemap.xml"
    sitemap.write_text(dated(sitemap.read_text(encoding="utf-8"), out), encoding="utf-8")
    return left


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit("usage: build-site.py <output directory>")
    for text in build(Path(sys.argv[1])):
        print("still English on zh/:", text[:120])
