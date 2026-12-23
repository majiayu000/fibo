// What a tap on a link in a chat does: a web address opens in the system, unless it is the
// computer's own (localhost), which the phone cannot reach; a file on the computer the phone
// can show opens in the preview (`app/file.tsx`); anything else copies its path or address.
// Why: docs/decisions/2026-11-27-phone-file-link-preview.md.
import { openable, pathOf } from './parse';

export type LinkTap = { kind: 'open'; url: string } | { kind: 'computer'; url: string } | { kind: 'preview'; path: string } | { kind: 'copy'; path: string };

/** What a screen that knows its conversation, so its folder, does with a file it names.
 * `media`: that computer also shows pictures and source files, and a path in backticks opens. */
export type FileOpener = { media: boolean; open: (path: string, written: 'link' | 'code') => void };

/** The names the computer shows as text beyond Markdown and `.txt`: `TEXT` and `NAMED` in
 * crates/fibo-host/src/remote/file.rs. It checks again, by the bytes too. */
const PICTURE = /\.(?:png|jpe?g|gif|webp)$/i;
const DOCUMENT = /\.(?:md|markdown|txt)$/i;
const SOURCE = new RegExp(
  `\\.(?:${[
    'log csv tsv diff patch rst adoc tex mdx rs toml lock js jsx mjs cjs ts tsx mts cts json jsonl json5 jsonc html htm css scss sass',
    'less vue svelte astro svg xml xsl yaml yml ini cfg conf properties plist py pyi ipynb rb php pl lua go java kt kts swift m mm c h',
    'cc cpp cxx hpp hh cs fs scala clj ex exs erl hs ml zig nim dart r jl sh bash zsh fish ps1 bat cmd sql graphql gql proto prisma',
    'tf gradle cmake mk metal glsl wgsl',
  ]
    .join(' ')
    .replaceAll(' ', '|')})$`,
  'i',
);
/** Files that go by a whole name. */
const NAMED = /(?:^|[\\/])(?:readme|licen[cs]e|copying|notice|changelog|authors|contributing|(?:gnu)?makefile|dockerfile|containerfile|justfile|procfile|gemfile|rakefile|podfile|brewfile|codeowners|\.git(?:ignore|attributes|modules)|\.editorconfig|\.dockerignore)$/i;
/** Files no phone preview takes, still files: a tap copies their path. */
const OTHER = /\.(?:pdf|docx?|xlsx?|pptx?|zip|gz|tgz|dmg|apk|mp4|mov|webm|mp3|wav|m4a|heic|psd|sqlite|db)$/i;

/** A file's path without the `#L12` an Agent adds to point at a line. */
const withoutAnchor = (path: string) => path.replace(/#[^/]*$/, '');
/** Nor `:12`, `:12:5` or `:12-20`. */
const withoutLine = (path: string) => withoutAnchor(path).replace(/(?::\d+){1,2}(?:-\d+)?$/, '');

/** The files every computer that has `file` previews; it checks again on its side. */
export const previewable = (path: string) => DOCUMENT.test(withoutAnchor(path));

function previewOf(path: string, media: boolean): string | null {
  if (previewable(path)) return withoutAnchor(path);
  if (!media) return null;
  const file = withoutLine(path);
  return DOCUMENT.test(file) || PICTURE.test(file) || SOURCE.test(file) || NAMED.test(file) ? file : null;
}

/** An address only the computer itself answers: opened on the phone it would be the phone's
 * own, and read as a service that is not running. With or without a scheme before a port. */
export function onComputer(url: string): boolean {
  const m = /^(?:https?:[\\/]*(?:[^\\/?#@]*@)?(\[[^\]]*\]|[^\\/?#:]*)|(\[[^\]]*\]|[^\\/?#:@]+):\d+(?=$|[\\/?#]))/i.exec(url.trim());
  const host = (m?.[1] ?? m?.[2] ?? '').toLowerCase().replace(/\.$/, '');
  return host === 'localhost' || host.endsWith('.localhost') || host === '0.0.0.0' || /^127(?:\.\d{1,3}){3}$/.test(host) || /^\[(?:::1?|::ffff:127\..*|0*(?::0*){6}:0*1?)\]$/.test(host);
}

/** `file`: the screen knows which conversation the link is in; without it a path is copied. */
export function tapOf(url: string, file?: { media: boolean }): LinkTap {
  // Chinese runs straight on from an address, and the parser takes its full stop along.
  if (onComputer(url)) return { kind: 'computer', url: url.replace(/[，。、；：！？）】」』]+$/, '') };
  if (openable(url)) return { kind: 'open', url };
  const path = pathOf(url);
  const shown = file ? previewOf(path, file.media) : null;
  return shown === null ? { kind: 'copy', path } : { kind: 'preview', path: shown };
}

/**
 * What a tap on something in backticks does, or null when it is not a file's name: words,
 * commands and code stay as they are. A path has a folder in it; a bare name counts only when
 * it is a document, a page or a picture, so `Node.js` and `foo.map` are left alone.
 */
export function codeTap(text: string, file?: { media: boolean }): LinkTap | null {
  if (!file?.media || text.length > 300 || /[\s*?<>|"'`$(){}[\],;=\\]|:\/\//.test(text) || /^(?:[-@]|\/\/)/.test(text)) return null;
  const path = withoutLine(text);
  const bare = !path.includes('/');
  if (bare ? DOCUMENT.test(path) || PICTURE.test(path) || /\.html?$/i.test(path) : previewOf(path, true) !== null) return { kind: 'preview', path };
  return !bare && OTHER.test(path) ? { kind: 'copy', path } : null;
}

/** Nested links start in the displayed file's folder, not the conversation's working directory. */
export function previewLocation(full: string) {
  // Backslashes can be part of a POSIX filename. The host returns an absolute path.
  const windows = /^(?:[a-z]:[\\/]|\\\\)/i.test(full);
  const slash = full.lastIndexOf('/');
  const end = 1 + (windows ? Math.max(slash, full.lastIndexOf('\\')) : slash);
  const folder = full.slice(0, end);
  const near = (path: string) => {
    if (/^[/~]/.test(path) || (windows && /^(?:[a-z]:[\\/]|\\)/i.test(path))) return path;
    return folder + (windows && folder.endsWith('\\') ? path.replace(/\//g, '\\') : path);
  };
  return { name: full.slice(end) || full, near };
}
