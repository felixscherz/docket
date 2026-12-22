//! Icons of bots and projects (docs/specs/icons.md): the `[icon]` settings, the icon they resolve to with the
//! defaults, and changing them.

use crate::paths;
use anyhow::{anyhow, bail, Context, Result};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::Read;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use unicode_segmentation::UnicodeSegmentation;

/// The settings in `[icon]`; any other is unknown.
pub const KEYS: &[&str] = &["color", "text", "image"];

const MAX_IMAGE: u64 = 1024 * 1024;

const PALETTE: &[(&str, &str)] = &[
    ("red", "#b05550"),
    ("orange", "#a95f23"),
    ("amber", "#996b00"),
    ("olive", "#777b0d"),
    ("green", "#3b8040"),
    ("teal", "#008478"),
    ("sky", "#007aa6"),
    ("blue", "#5171bb"),
    ("violet", "#8560ac"),
    ("pink", "#a7547e"),
];

const NOT_A_TABLE: &str = "icon is not a table";

/// Whose icon it is: what the problems call its folder.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Owner {
    Bot,
    Project,
}

impl Owner {
    fn what(self) -> &'static str {
        match self {
            Owner::Bot => "bot",
            Owner::Project => "project",
        }
    }
}

/// A new icon setting for each given field, and the fields to remove.
#[derive(Clone, Debug, Default)]
pub struct Change {
    pub color: Option<String>,
    pub text: Option<String>,
    pub image: Option<String>,
    pub clear: Vec<String>,
}

// ---------- defaults ----------

fn fnv1a32(bytes: &[u8]) -> u32 {
    bytes.iter().fold(0x811c_9dc5, |h, b| {
        (h ^ u32::from(*b)).wrapping_mul(0x0100_0193)
    })
}

fn fnv1a64(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

pub fn default_color(name: &str) -> &'static str {
    PALETTE[fnv1a32(name.as_bytes()) as usize % PALETTE.len()].1
}

pub fn default_text(name: &str) -> String {
    let starts_alnum = |g: &&str| g.chars().next().is_some_and(char::is_alphanumeric);
    let Some(g) = name
        .graphemes(true)
        .find(starts_alnum)
        .or_else(|| name.graphemes(true).next())
    else {
        return "?".into();
    };
    let upper = g.to_uppercase();
    if upper.graphemes(true).count() == 1 {
        upper
    } else {
        g.into()
    }
}

// ---------- checking settings ----------

/// A setting as a problem shows it: a string as it is, anything else as TOML.
fn shown(v: &toml::Value) -> String {
    v.as_str().map_or_else(|| v.to_string(), str::to_string)
}

fn check_color(v: &toml::Value) -> Result<String, String> {
    if let Some(s) = v.as_str() {
        if let Some((_, hex)) = PALETTE.iter().find(|(n, _)| *n == s) {
            return Ok(hex.to_string());
        }
        if s.strip_prefix('#')
            .is_some_and(|h| h.len() == 6 && h.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            return Ok(s.to_ascii_lowercase());
        }
    }
    Err(format!(
        "icon color \"{}\" is not a palette name or #rrggbb",
        shown(v)
    ))
}

fn check_text(v: &toml::Value) -> Result<String, String> {
    if let Some(s) = v.as_str() {
        if (1..=2).contains(&s.graphemes(true).count())
            && !s.chars().any(|c| c.is_whitespace() || c.is_control())
        {
            return Ok(s.to_string());
        }
    }
    Err(format!(
        "icon text \"{}\" must be one or two characters",
        shown(v)
    ))
}

/// The end of the `<!DOCTYPE …>` at the start of `s`, past quoted strings, comments and its `[…]` subset.
fn doctype_end(s: &[u8]) -> Option<usize> {
    let mut quote = None;
    let mut subset = false;
    let mut i = 0;
    while i < s.len() {
        let b = s[i];
        match quote {
            Some(q) => {
                if b == q {
                    quote = None;
                }
            }
            None if s[i..].starts_with(b"<!--") => {
                i += 4 + find(&s[i + 4..], b"-->")? + 2;
            }
            None => match b {
                b'"' | b'\'' => quote = Some(b),
                b'[' => subset = true,
                b']' => subset = false,
                b'>' if !subset => return Some(i + 1),
                _ => {}
            },
        }
        i += 1;
    }
    None
}

fn find(s: &[u8], what: &[u8]) -> Option<usize> {
    s.windows(what.len()).position(|w| w == what)
}

fn is_svg(bytes: &[u8]) -> bool {
    let mut s = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    loop {
        s = s.trim_ascii_start();
        let end = if s.starts_with(b"<?xml") {
            find(s, b"?>").map(|i| i + 2)
        } else if s.starts_with(b"<!--") {
            find(&s[4..], b"-->").map(|i| i + 7)
        } else if s
            .get(..9)
            .is_some_and(|d| d.eq_ignore_ascii_case(b"<!DOCTYPE"))
        {
            doctype_end(s)
        } else {
            return s.starts_with(b"<svg");
        };
        match end {
            Some(e) => s = &s[e..],
            None => return false,
        }
    }
}

/// The content type of an image, from its bytes.
fn sniff(b: &[u8]) -> Option<&'static str> {
    if b.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if b.starts_with(b"\xff\xd8\xff") {
        Some("image/jpeg")
    } else if b.starts_with(b"GIF87a") || b.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if b.starts_with(b"RIFF") && b.get(8..12) == Some(b"WEBP") {
        Some("image/webp")
    } else if is_svg(b) {
        Some("image/svg+xml")
    } else {
        None
    }
}

fn extension(mime: &str) -> &'static str {
    match mime {
        "image/png" => "png",
        "image/jpeg" => "jpg",
        "image/gif" => "gif",
        "image/webp" => "webp",
        _ => "svg",
    }
}

/// A regular file of a size an icon may have, open, with its token.
struct Opened {
    file: std::fs::File,
    token: String,
}

/// Open an image at a resolved path. `given` is the path as the problems show it.
fn open_image(path: &Path, given: &str) -> Result<Opened, String> {
    let unreadable = |e: std::io::Error| format!("icon image {given}: cannot be read: {e}");
    // Before opening it: opening a FIFO would wait for a writer.
    if !std::fs::metadata(path).map_err(unreadable)?.is_file() {
        return Err(format!("icon image {given} is not a file"));
    }
    let file = std::fs::File::open(path).map_err(unreadable)?;
    let m = file.metadata().map_err(unreadable)?;
    if m.len() > MAX_IMAGE {
        return Err(format!(
            "icon image {given} is larger than 1 MiB ({:.1} MiB)",
            m.len() as f64 / MAX_IMAGE as f64
        ));
    }
    let id = format!(
        "{}\0{}\0{}.{}\0{}",
        path.display(),
        m.len(),
        m.mtime(),
        m.mtime_nsec(),
        m.ino()
    );
    Ok(Opened {
        file,
        token: format!("{:016x}", fnv1a64(id.as_bytes())),
    })
}

/// An open image's bytes and content type.
fn read_image(o: Opened, given: &str) -> Result<(Vec<u8>, &'static str), String> {
    let mut bytes = Vec::new();
    o.file
        .take(MAX_IMAGE + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("icon image {given}: cannot be read: {e}"))?;
    if bytes.len() as u64 > MAX_IMAGE {
        return Err(format!("icon image {given} is larger than 1 MiB (1.0 MiB)"));
    }
    let mime = sniff(&bytes)
        .ok_or_else(|| format!("icon image {given} is not PNG, JPEG, GIF, WebP or SVG"))?;
    Ok((bytes, mime))
}

/// Is the image with this token one? Its bytes are read once per token, so a snapshot does not read it again.
fn check_type(o: Opened, given: &str) -> Result<String, String> {
    static SEEN: Mutex<Option<HashMap<String, bool>>> = Mutex::new(None);
    let token = o.token.clone();
    let known = SEEN
        .lock()
        .unwrap()
        .as_ref()
        .and_then(|m| m.get(&token).copied());
    let not_image = || format!("icon image {given} is not PNG, JPEG, GIF, WebP or SVG");
    if let Some(ok) = known {
        return if ok { Ok(token) } else { Err(not_image()) };
    }
    let r = read_image(o, given);
    // A failed read is tried again; what the bytes are is remembered.
    if r.is_ok() || r.as_ref().is_err_and(|e| *e == not_image()) {
        let mut seen = SEEN.lock().unwrap();
        let map = seen.get_or_insert_with(HashMap::new);
        if map.len() >= 1024 {
            map.clear();
        }
        map.insert(token.clone(), r.is_ok());
    }
    r.map(|_| token)
}

/// The file an `image` setting names, resolved, when it is inside the folder.
fn image_path(dir: &Path, owner: Owner, setting: &str, given: &str) -> Result<PathBuf, String> {
    let outside = || format!("icon image {given} is outside the {} folder", owner.what());
    if setting.starts_with('/') || setting.starts_with('~') {
        return Err(outside());
    }
    let dir = dir
        .canonicalize()
        .map_err(|e| format!("icon image {given}: cannot be read: {e}"))?;
    match dir.join(setting).canonicalize() {
        Ok(p) if p.starts_with(&dir) => Ok(p),
        Ok(_) => Err(outside()),
        Err(_) if !normalize(&dir.join(setting)).starts_with(&dir) => Err(outside()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            Err(format!("icon image {given}: not found"))
        }
        Err(e) => Err(format!("icon image {given}: cannot be read: {e}")),
    }
}

/// Without `.` and `..`, by the path alone.
fn normalize(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            std::path::Component::ParentDir => {
                out.pop();
            }
            std::path::Component::CurDir => {}
            other => out.push(other),
        }
    }
    out
}

fn image_setting(v: &toml::Value) -> Result<&str, String> {
    v.as_str()
        .ok_or_else(|| format!("icon image {v} is not a path"))
}

// ---------- the resolved icon ----------

/// The icon of a bot or project as every client draws it. `icon` is the `icon` setting as read, if any.
pub fn resolve(dir: &Path, owner: Owner, name: &str, icon: Option<&toml::Value>) -> Value {
    let mut problems = Vec::new();
    if icon.is_some_and(|i| !i.is_table()) {
        problems.push(NOT_A_TABLE.to_string());
    }
    let mut part = |key: &str, check: &dyn Fn(&toml::Value) -> Result<String, String>| {
        let v = icon?.as_table()?.get(key)?;
        check(v).map_err(|e| problems.push(e)).ok()
    };
    let color = part("color", &check_color);
    let text = part("text", &check_text);
    let image = part("image", &|v| {
        let s = image_setting(v)?;
        check_type(open_image(&image_path(dir, owner, s, s)?, s)?, s)
    });
    json!({
        "text": text.unwrap_or_else(|| default_text(name)),
        "color": color.unwrap_or_else(|| default_color(name).to_string()),
        "image": image,
        "problem": (!problems.is_empty()).then(|| problems.join("; ")),
    })
}

/// `icon_show`: the settings as written and the resolved icon.
pub fn show(dir: &Path, owner: Owner, name: &str, icon: Option<&toml::Value>) -> Value {
    let written = |key: &str| {
        icon.and_then(|i| i.as_table())
            .and_then(|t| t.get(key))
            .map(|v| serde_json::to_value(v).unwrap_or_else(|_| json!(v.to_string())))
    };
    json!({
        "settings": {"color": written("color"), "text": written("text"), "image": written("image")},
        "icon": resolve(dir, owner, name, icon),
    })
}

/// `icon_read`: the image's content type, bytes and token.
pub fn read(dir: &Path, owner: Owner, icon: Option<&toml::Value>) -> Result<Value> {
    use base64::Engine;
    let Some(v) = icon.and_then(|i| i.as_table()).and_then(|t| t.get("image")) else {
        bail!("no icon image");
    };
    let read = || {
        let s = image_setting(v)?;
        let o = open_image(&image_path(dir, owner, s, s)?, s)?;
        let token = o.token.clone();
        let (bytes, mime) = read_image(o, s)?;
        Ok::<_, String>(json!({"mime": mime, "v": token,
            "data": base64::engine::general_purpose::STANDARD.encode(bytes)}))
    };
    read().map_err(|e| anyhow!(e))
}

// ---------- changing it ----------

/// An image to record: a file in the folder, or a copy to make in it.
enum NewImage {
    Inside(String),
    Copy { name: String, bytes: Vec<u8> },
}

/// A checked change, ready to write.
pub struct Checked {
    color: Option<String>,
    text: Option<String>,
    image: Option<NewImage>,
    clear: Vec<String>,
}

/// `path` relative to `dir` when it is inside it, by the path as given: a symlink in the folder is inside, wherever
/// it leads.
fn inside(dir: &Path, path: &Path) -> Option<PathBuf> {
    let dir = dir.canonicalize().ok()?;
    let at = path
        .ancestors()
        .find(|a| a.canonicalize().is_ok_and(|c| c == dir))?;
    let rel = path.strip_prefix(at).ok()?;
    Some(if rel.as_os_str().is_empty() {
        PathBuf::from(".")
    } else {
        rel.to_path_buf()
    })
}

/// Check every given value as the resolved icon would, changing nothing.
pub fn check(dir: &Path, owner: Owner, change: Change, cwd: &Path) -> Result<Checked> {
    for k in &change.clear {
        let set = match k.as_str() {
            "color" => &change.color,
            "text" => &change.text,
            "image" => &change.image,
            _ => bail!("no icon setting {k}"),
        };
        if set.is_some() {
            bail!("--{k} and --no-{k} cannot be combined");
        }
    }
    let run = || {
        if let Some(c) = &change.color {
            check_color(&toml::Value::String(c.clone()))?;
        }
        if let Some(t) = &change.text {
            check_text(&toml::Value::String(t.clone()))?;
        }
        let Some(given) = &change.image else {
            return Ok(None);
        };
        let path = normalize(&cwd.join(paths::expand_tilde(given)));
        if let Some(rel) = inside(dir, &path) {
            let rel = rel
                .to_str()
                .ok_or_else(|| format!("icon image {given} is not a path"))?;
            check_type(
                open_image(&image_path(dir, owner, rel, given)?, given)?,
                given,
            )?;
            return Ok(Some(NewImage::Inside(rel.to_string())));
        }
        let resolved = path.canonicalize().map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                format!("icon image {given}: not found")
            } else {
                format!("icon image {given}: cannot be read: {e}")
            }
        })?;
        let (bytes, mime) = read_image(open_image(&resolved, given)?, given)?;
        Ok(Some(NewImage::Copy {
            name: format!("icon.{}", extension(mime)),
            bytes,
        }))
    };
    let image = run().map_err(|e: String| anyhow!(e))?;
    Ok(Checked {
        color: change.color,
        text: change.text,
        image,
        clear: change.clear,
    })
}

/// Remove `[icon]`'s `key` from the text, or the whole empty `[icon]` when `key` is `None`. The lines are cut out, so
/// comments around them stay; what cannot be cut that way is removed by the TOML editor.
fn without(text: &str, key: Option<&str>) -> Result<String> {
    let mut doc: toml_edit::DocumentMut = text.parse()?;
    match key {
        Some(k) => {
            let icon = doc.get_mut("icon").and_then(|i| i.as_table_like_mut());
            if icon.and_then(|t| t.remove(k)).is_none() {
                return Ok(text.to_string());
            }
        }
        None => {
            doc.remove("icon");
        }
    }
    let edited = doc.to_string();
    let cut = || {
        let doc = toml_edit::ImDocument::parse(text).ok()?;
        let icon = doc.get("icon")?.as_table()?;
        let span = match key {
            Some(k) => {
                let (key, item) = icon.get_key_value(k)?;
                key.span()?.start..item.span()?.end
            }
            None => icon.span()?,
        };
        let start = text[..span.start].rfind('\n').map_or(0, |i| i + 1);
        let end = text[span.end..]
            .find('\n')
            .map_or(text.len(), |i| span.end + i + 1);
        Some(format!("{}{}", &text[..start], &text[end..]))
    };
    let parsed = |s: &str| toml::from_str::<toml::Table>(s).ok();
    // Cutting the last key of `icon.color = …` removes `icon` too, where the editor may leave it empty.
    let same = |a: &str| {
        let strip = |t: Option<toml::Table>| {
            t.map(|mut t| {
                if t.get("icon")
                    .and_then(|i| i.as_table())
                    .is_some_and(|i| i.is_empty())
                {
                    t.remove("icon");
                }
                t
            })
        };
        parsed(a).is_some() && strip(parsed(a)) == strip(parsed(&edited))
    };
    Ok(cut().filter(|c| same(c)).unwrap_or(edited))
}

/// The text of `bot.toml` or `docket.toml` with a checked change made, keeping comments and formatting.
fn edit(text: &str, change: &Checked) -> Result<String> {
    let mut text = text.to_string();
    for k in &change.clear {
        text = without(&text, Some(k))?;
    }
    let image = change.image.as_ref().map(|i| match i {
        NewImage::Inside(p) => p.as_str(),
        NewImage::Copy { name, .. } => name.as_str(),
    });
    let set: Vec<(&str, &str)> = [
        ("color", change.color.as_deref()),
        ("text", change.text.as_deref()),
        ("image", image),
    ]
    .into_iter()
    .filter_map(|(k, v)| Some((k, v?)))
    .collect();
    if !set.is_empty() {
        let mut doc: toml_edit::DocumentMut = text.parse()?;
        let icon = doc
            .entry("icon")
            .or_insert_with(|| toml_edit::Item::Table(toml_edit::Table::new()))
            .as_table_like_mut()
            .ok_or_else(|| anyhow!(NOT_A_TABLE))?;
        for (k, v) in set {
            let mut new = toml_edit::Value::from(v);
            match icon.get_mut(k).and_then(|i| i.as_value_mut()) {
                Some(old) => {
                    // The comment after the value stays.
                    *new.decor_mut() = old.decor().clone();
                    *old = new;
                }
                None => {
                    icon.insert(k, toml_edit::Item::Value(new));
                }
            }
        }
        text = doc.to_string();
    }
    let empty = text
        .parse::<toml_edit::DocumentMut>()?
        .get("icon")
        .and_then(|i| i.as_table_like())
        .is_some_and(|t| t.is_empty());
    if empty {
        text = without(&text, None)?;
    }
    Ok(text)
}

/// Write a checked change to `file` in the bot's or project's folder, whose lock the caller holds. `current` is the
/// `icon` setting the file has now. A failure leaves every file as it was.
pub fn write(
    dir: &Path,
    file: &str,
    text: &str,
    current: Option<&toml::Value>,
    change: &Checked,
) -> Result<()> {
    if current.is_some_and(|i| !i.is_table()) {
        bail!(NOT_A_TABLE);
    }
    let path = dir.join(file);
    let new = edit(text, change)?;
    let save =
        || paths::write_atomic(&path, &new).with_context(|| format!("writing {}", path.display()));
    let Some(NewImage::Copy { name, bytes }) = &change.image else {
        return save();
    };
    let dest = dir.join(name);
    let exists = dest.symlink_metadata().is_ok();
    if exists {
        let now = current
            .and_then(|i| i.get("image"))
            .and_then(|v| v.as_str())
            .map(|s| normalize(&dir.join(s)));
        let is_current = now.is_some_and(|p| {
            p == dest || matches!((p.canonicalize(), dest.canonicalize()), (Ok(a), Ok(b)) if a == b)
        });
        if !is_current || dest.is_dir() {
            bail!("{} already exists", dest.display());
        }
    }
    // The new image and the one it replaces wait in `.docket/`, so each step is one rename.
    let hold = dir.join(".docket");
    std::fs::create_dir_all(&hold)?;
    let (fresh, old) = (hold.join("icon.new"), hold.join("icon.old"));
    let copy = || -> std::io::Result<()> {
        std::fs::write(&fresh, bytes)?;
        if exists {
            std::fs::rename(&dest, &old)?;
        }
        std::fs::rename(&fresh, &dest)
    };
    let result = copy()
        .with_context(|| format!("writing {}", dest.display()))
        .and_then(|()| save());
    if result.is_err() {
        let _ = std::fs::remove_file(&fresh);
        if !exists {
            let _ = std::fs::remove_file(&dest);
        } else if old.symlink_metadata().is_ok() {
            let _ = std::fs::rename(&old, &dest);
        }
    } else if exists {
        let _ = std::fs::remove_file(&old);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_texts() {
        for (name, want) in [
            ("acme-po", "A"),
            ("7042-hotfix", "7"),
            (".dotfiles", "D"),
            ("élan", "É"),
            ("e\u{301}lan", "E\u{301}"),
            ("ßeta", "ß"),
            ("日本", "日"),
            ("🦀", "🦀"),
            ("👩‍💻-x", "X"),
            ("--", "-"),
            ("", "?"),
        ] {
            assert_eq!(default_text(name), want, "{name}");
        }
    }

    #[test]
    fn the_hash_and_the_palette_are_fixed() {
        // Published FNV-1a vectors.
        assert_eq!(fnv1a32(b""), 0x811c_9dc5);
        assert_eq!(fnv1a32(b"a"), 0xe40c_292c);
        assert_eq!(fnv1a32(b"foobar"), 0xbf9c_f968);
        for (name, color) in [
            ("po", "#8560ac"),
            ("acme-po", "#777b0d"),
            ("acme", "#008478"),
            ("docket", "#5171bb"),
        ] {
            assert_eq!(default_color(name), color, "{name}");
        }
    }

    #[test]
    fn every_palette_colour_contrasts_with_white_text_and_the_dark_background() {
        fn luminance(hex: &str) -> f64 {
            let c = |i: usize| {
                let x = f64::from(u8::from_str_radix(&hex[i..i + 2], 16).unwrap()) / 255.0;
                if x <= 0.04045 {
                    x / 12.92
                } else {
                    ((x + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * c(1) + 0.7152 * c(3) + 0.0722 * c(5)
        }
        for (name, hex) in PALETTE {
            let l = luminance(hex) + 0.05;
            assert!(1.05 / l >= 4.5, "{name} against white");
            assert!(l / (luminance("#161616") + 0.05) >= 3.0, "{name} on dark");
        }
    }

    #[test]
    fn images_are_known_by_their_bytes() {
        for (bytes, want) in [
            (&b"\x89PNG\r\n\x1a\nrest"[..], Some("image/png")),
            (b"\xff\xd8\xff\xe0", Some("image/jpeg")),
            (b"GIF89a", Some("image/gif")),
            (b"RIFF\0\0\0\0WEBPVP8 ", Some("image/webp")),
            (b"RIFF\0\0\0\0WAVE", None),
            (b"<svg/>", Some("image/svg+xml")),
            (
                b"\xef\xbb\xbf \n<?xml version=\"1.0\"?>\n<!-- a > b -->\n<svg>",
                Some("image/svg+xml"),
            ),
            (
                b"<!DOCTYPE svg PUBLIC \"-//W3C//DTD SVG 1.1//EN\" \"http://x/svg11.dtd\">\n<svg>",
                Some("image/svg+xml"),
            ),
            (
                b"<!DOCTYPE svg [ <!ENTITY a \"]>\"> <!-- it's --> ]><svg>",
                Some("image/svg+xml"),
            ),
            (b"<!DOCTYPE html><html><svg>", None),
            (b"<!-- <svg>", None),
            (b"hello", None),
            (b"", None),
        ] {
            assert_eq!(sniff(bytes), want, "{}", String::from_utf8_lossy(bytes));
        }
    }

    fn change(color: Option<&str>, clear: &[&str]) -> Checked {
        Checked {
            color: color.map(Into::into),
            text: None,
            image: None,
            clear: clear.iter().map(|s| s.to_string()).collect(),
        }
    }

    #[test]
    fn editing_keeps_comments_and_drops_an_empty_table() {
        let text = "name = \"po\" # me\n\n# about the icon\n[icon]\n# the colour\ncolor = \"red\" # mine\ntext = \"PO\"\n\n# events\n[[on]]\nevent = \"notify\"\nrun = \"x\"\n";
        assert_eq!(
            edit(text, &change(Some("blue"), &[])).unwrap(),
            text.replace("\"red\"", "\"blue\"")
        );
        assert_eq!(
            edit(text, &change(None, &["color"])).unwrap(),
            text.replace("color = \"red\" # mine\n", "")
        );
        assert_eq!(
            edit(text, &change(None, &["color", "text"])).unwrap(),
            "name = \"po\" # me\n\n# about the icon\n# the colour\n\n# events\n[[on]]\nevent = \"notify\"\nrun = \"x\"\n"
        );
        // Clearing what is not set changes nothing.
        assert_eq!(edit(text, &change(None, &["image"])).unwrap(), text);
    }

    #[test]
    fn editing_other_ways_to_write_the_table() {
        for text in [
            "name = \"po\"\nicon = { color = \"red\" }\n",
            "name = \"po\"\nicon.color = \"red\"\n",
        ] {
            let new = edit(text, &change(Some("blue"), &[])).unwrap();
            assert_eq!(new, text.replace("red", "blue"));
            let gone = edit(text, &change(None, &["color"])).unwrap();
            assert_eq!(gone, "name = \"po\"\n");
        }
    }
}
