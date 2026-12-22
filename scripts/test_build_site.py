"""The built website: both home pages, links between them, and head text a search result can show."""

import html
import importlib.util
import json
import re
import tempfile
import unittest
from pathlib import Path

SPEC = importlib.util.spec_from_file_location("build_site", Path(__file__).with_name("build-site.py"))
build_site = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(build_site)
HOME = "https://fibo.page/"


def width(text):
    """Columns as a search result counts them: a Chinese character takes two."""
    return sum(2 if ord(c) > 0x2E7F else 1 for c in text)


class Site(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.temp = tempfile.TemporaryDirectory()
        cls.out = Path(cls.temp.name)
        build_site.build(cls.out)
        cls.pages = {p.relative_to(cls.out).as_posix(): p.read_text(encoding="utf-8") for p in cls.out.rglob("*.html")}

    @classmethod
    def tearDownClass(cls):
        cls.temp.cleanup()

    def address(self, name):
        return HOME + re.sub(r"(^|/)index\.html$", r"\1", name)

    def test_chinese_home_is_chinese_without_scripts(self):
        page = self.pages["zh/index.html"]
        self.assertIn('<html lang="zh-CN"', page)
        self.assertRegex(re.search(r"<h1>(.*?)</h1>", page, re.S)[1], "[\u4e00-\u9fff]")
        self.assertNotIn("Is Fibo a terminal or an agent?", page)
        self.assertNotIn("location.replace", page)  # it would send the reader round in circles

    def test_each_page_names_itself_and_its_translation(self):
        for name, page in self.pages.items():
            with self.subTest(page=name):
                self.assertIn(f'<link rel="canonical" href="{self.address(name)}">', page)
                others = dict(re.findall(r'hreflang="([\w-]+)" href="(https://fibo\.page/[^"]*)"', page))
                self.assertIn(self.address(name), others.values())
                for lang in ("en", "zh-CN"):
                    other = next(p for n, p in self.pages.items() if self.address(n) == others[lang])
                    self.assertIn(f'href="{self.address(name)}"', other)

    def test_titles_and_descriptions_fit_a_search_result(self):
        for name, page in self.pages.items():
            with self.subTest(page=name):
                title = html.unescape(re.search(r"<title>(.*?)</title>", page)[1]).split(" · Fibo ")[0]
                about = html.unescape(re.search(r'<meta name="description" content="([^"]*)"', page)[1])
                self.assertLessEqual(width(title), 60, title)
                self.assertLessEqual(width(about), 185, about)

    def test_structured_data_parses(self):
        for name, page in self.pages.items():
            for raw in re.findall(r'<script type="application/ld\+json">(.*?)</script>', page, re.S):
                with self.subTest(page=name):
                    json.loads(raw)
        for name in ("index.html", "zh/index.html"):
            self.assertIn('"@type": "SoftwareApplication"', self.pages[name])

    def test_local_links_exist(self):
        for name, page in self.pages.items():
            page = re.sub(r"<script(?! src).*?</script>", "", page, flags=re.S)
            for link in re.findall(r'\b(?:href|src|poster)="([^"#?]+)', page):
                if re.match(r"[a-z]+:", link):
                    continue
                with self.subTest(page=name, link=link):
                    target = (self.out / name).parent / link
                    self.assertTrue((target / "index.html" if target.is_dir() else target).is_file())

    def test_pictures_named_in_a_style_are_not_looked_up_under_zh(self):
        # url() inside a custom property resolves where it is used: in the page, that is zh/.
        for style in re.findall(r'style="([^"]*)"|<style>(.*?)</style>', self.pages["zh/index.html"], re.S):
            self.assertNotRegex("".join(style), r"var\(--[pw]-|url\((?!data:|#)")

    def test_sitemap_lists_every_page(self):
        listed = re.findall(r"<loc>(.*?)</loc>", (self.out / "sitemap.xml").read_text(encoding="utf-8"))
        self.assertCountEqual(listed, [self.address(name) for name in self.pages])


if __name__ == "__main__":
    unittest.main()
