//! A small hand-written scanner over the head of an HTML page (ruling R8): it reads `<title>` and the `<meta>` tags a
//! preview uses, skips comments, scripts and styles, and stops at `</head>` or `<body>`. It never builds a tree, never
//! runs anything and never allocates more than the strings it returns. Text is entity-decoded; [`clean`] makes it safe
//! to show.

/// What a page says about itself, raw (decoded, not yet [`clean`]ed).
#[derive(Default, PartialEq, Eq)]
pub struct Meta {
    pub title: Option<String>,
    pub description: Option<String>,
    pub image: Option<String>,
}

/// Page text: never printed.
impl std::fmt::Debug for Meta {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Meta")
            .field("title", &self.title.is_some())
            .field("description", &self.description.is_some())
            .field("image", &self.image.is_some())
            .finish()
    }
}

/// The preview fields of `head`: `og:title`, else `twitter:title`, else `<title>`; `og:description`, else the
/// `description` meta; `og:image`. The first tag of each kind wins.
pub fn head_meta(head: &[u8]) -> Meta {
    let html = String::from_utf8_lossy(head);
    let s = html.as_ref();
    let b = s.as_bytes();
    let mut found = Found::default();
    let mut i = 0;
    while let Some(off) = s[i..].find('<') {
        i += off;
        let rest = &b[i..];
        if rest.starts_with(b"<!--") {
            i = match s[i + 4..].find("-->") {
                Some(end) => i + 4 + end + 3,
                None => break,
            };
            continue;
        }
        let name = tag_name(&rest[1..]);
        if name.is_empty() {
            i += 1;
            continue;
        }
        if name.eq_ignore_ascii_case("/head") || name.eq_ignore_ascii_case("body") {
            break;
        }
        let Some(end) = tag_end(b, i + 1 + name.len()) else {
            break;
        };
        let attrs = &s[i + 1 + name.len()..end];
        i = end + 1;
        if name.eq_ignore_ascii_case("meta") {
            found.meta(attrs);
        } else if name.eq_ignore_ascii_case("title") {
            let close = find_ci(b, i, b"</title");
            let stop = close.unwrap_or(b.len());
            if found.title.is_none() {
                found.title = Some(decode(&s[i..stop]));
            }
            i = stop;
        } else if ["script", "style", "noscript", "template", "textarea"]
            .iter()
            .any(|raw| name.eq_ignore_ascii_case(raw))
        {
            let close = format!("</{}", name.to_ascii_lowercase());
            match find_ci(b, i, close.as_bytes()) {
                Some(at) => i = at + close.len(),
                None => break,
            }
        }
    }
    Meta {
        title: found.og_title.or(found.twitter_title).or(found.title),
        description: found.og_description.or(found.description),
        image: found.og_image,
    }
}

#[derive(Default)]
struct Found {
    og_title: Option<String>,
    twitter_title: Option<String>,
    title: Option<String>,
    og_description: Option<String>,
    description: Option<String>,
    og_image: Option<String>,
}

impl Found {
    fn meta(&mut self, attrs: &str) {
        let mut key = None;
        let mut content = None;
        for (name, value) in attributes(attrs) {
            if name.eq_ignore_ascii_case("property") || name.eq_ignore_ascii_case("name") {
                key.get_or_insert(value.to_ascii_lowercase());
            } else if name.eq_ignore_ascii_case("content") {
                content.get_or_insert(value);
            }
        }
        let (Some(key), Some(content)) = (key, content) else {
            return;
        };
        let slot = match key.trim() {
            "og:title" => &mut self.og_title,
            "twitter:title" => &mut self.twitter_title,
            "og:description" => &mut self.og_description,
            "description" => &mut self.description,
            "og:image" => &mut self.og_image,
            _ => return,
        };
        if slot.is_none() {
            *slot = Some(decode(content));
        }
    }
}

/// The tag name at the start of `b` (after `<`): an optional `/`, then ASCII letters and digits.
fn tag_name(b: &[u8]) -> &str {
    let mut n = usize::from(b.first() == Some(&b'/'));
    while b.get(n).is_some_and(u8::is_ascii_alphanumeric) {
        n += 1;
    }
    if n == usize::from(b.first() == Some(&b'/')) {
        return "";
    }
    // ASCII only, so the slice is valid UTF-8.
    std::str::from_utf8(&b[..n]).unwrap_or("")
}

/// The index of the `>` closing the tag whose attributes start at `from`, past quoted values.
fn tag_end(b: &[u8], from: usize) -> Option<usize> {
    let mut quote = None;
    for (k, &c) in b.iter().enumerate().skip(from) {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => {}
            None if c == b'"' || c == b'\'' => quote = Some(c),
            None if c == b'>' => return Some(k),
            None => {}
        }
    }
    None
}

/// The first ASCII-case-insensitive match of `needle` in `b` at or after `from`.
fn find_ci(b: &[u8], from: usize, needle: &[u8]) -> Option<usize> {
    if from > b.len() || needle.is_empty() {
        return None;
    }
    b[from..]
        .windows(needle.len())
        .position(|w| w.eq_ignore_ascii_case(needle))
        .map(|p| from + p)
}

/// `name=value` pairs of a tag's attribute text; a value is double- or single-quoted or bare; a name without a value
/// is skipped.
fn attributes(s: &str) -> Vec<(&str, &str)> {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        while i < b.len() && (b[i].is_ascii_whitespace() || b[i] == b'/') {
            i += 1;
        }
        let start = i;
        while i < b.len() && !b[i].is_ascii_whitespace() && b[i] != b'=' && b[i] != b'/' {
            i += 1;
        }
        let name = &s[start..i];
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= b.len() || b[i] != b'=' {
            if name.is_empty() {
                i += 1;
            }
            continue;
        }
        i += 1;
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        let value = match b.get(i) {
            Some(&q @ (b'"' | b'\'')) => {
                let from = i + 1;
                let to = s[from..].find(char::from(q)).map_or(b.len(), |p| from + p);
                i = (to + 1).min(b.len());
                &s[from..to]
            }
            Some(_) => {
                let from = i;
                while i < b.len() && !b[i].is_ascii_whitespace() {
                    i += 1;
                }
                &s[from..i]
            }
            None => "",
        };
        if !name.is_empty() {
            out.push((name, value));
        }
    }
    out
}

/// Decodes the character references a head uses: the five XML ones, `&nbsp;`, and decimal and hexadecimal numeric
/// references. A reference to an invalid scalar value becomes U+FFFD; an unknown one stays as written.
fn decode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let end = rest[1..]
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '#'))
            .map(|p| p + 1);
        let (name, consumed) = match end {
            Some(e) if rest.as_bytes()[e] == b';' => (&rest[1..e], e + 1),
            _ => {
                out.push('&');
                rest = &rest[1..];
                continue;
            }
        };
        let decoded = match name {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "nbsp" => Some('\u{a0}'),
            n if n.starts_with("#x") || n.starts_with("#X") => Some(
                u32::from_str_radix(&n[2..], 16)
                    .ok()
                    .and_then(char::from_u32)
                    .unwrap_or('\u{fffd}'),
            ),
            n if n.starts_with('#') => Some(
                n[1..]
                    .parse::<u32>()
                    .ok()
                    .and_then(char::from_u32)
                    .unwrap_or('\u{fffd}'),
            ),
            _ => None,
        };
        match decoded {
            Some(c) => {
                out.push(c);
                rest = &rest[consumed..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// Text fit to show: control, bidi-control and zero-width characters dropped, every run of white space one space,
/// trimmed, and cut at a character boundary to at most `max` bytes.
pub fn clean(s: &str, max: usize) -> String {
    let mut out = String::with_capacity(s.len().min(max));
    let mut space = false;
    for c in s.chars() {
        if c.is_whitespace() {
            space = true;
            continue;
        }
        if invisible(c) {
            continue;
        }
        let extra = usize::from(space && !out.is_empty());
        if out.len() + extra + c.len_utf8() > max {
            break;
        }
        if extra == 1 {
            out.push(' ');
        }
        space = false;
        out.push(c);
    }
    out
}

/// Controls (Cc, Cf's bidi marks and isolates), zero-width characters, the byte order mark and the soft hyphen.
fn invisible(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{00ad}'
                | '\u{061c}'
                | '\u{180e}'
                | '\u{200b}'..='\u{200f}'
                | '\u{202a}'..='\u{202e}'
                | '\u{2060}'..='\u{2064}'
                | '\u{2066}'..='\u{2069}'
                | '\u{feff}'
        )
}
