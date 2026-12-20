//! Mails lesen und schreiben: Kopfzeilen, Zeichensätze, Anhänge, HTML als Text.

pub fn b64(d: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::with_capacity(d.len().div_ceil(3) * 4);
    for c in d.chunks(3) {
        let v = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            s.push(if i <= c.len() { T[(v >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    s
}

/// Großzügig: was nicht zu Base64 gehört, wird übergangen
pub fn unb64(d: &[u8]) -> Vec<u8> {
    let clean: String = d.iter().filter(|c| c.is_ascii_alphanumeric() || matches!(c, b'+' | b'/')).map(|&c| c as char).collect();
    lucent_crypto::x509::base64(&clean).unwrap_or_default()
}

fn unqp(d: &[u8], header: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(d.len());
    let mut i = 0;
    while i < d.len() {
        match d[i] {
            b'=' => {
                let hex = d.get(i + 1..i + 3).and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok());
                if let Some(b) = hex {
                    out.push(b);
                    i += 3;
                    continue;
                }
                // Weicher Umbruch: „=“ am Zeilenende
                let rest = &d[i + 1..];
                let eol = rest.iter().position(|b| *b == b'\n');
                match eol {
                    Some(n) if rest[..n].iter().all(|b| b.is_ascii_whitespace()) => i += n + 2,
                    _ => {
                        out.push(b'=');
                        i += 1;
                    }
                }
                continue;
            }
            b'_' if header => out.push(b' '),
            b => out.push(b),
        }
        i += 1;
    }
    out
}

pub fn charset(d: &[u8], name: &str) -> String {
    const WIN: [char; 32] = ['€', ' ', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', ' ', 'Ž', ' ', ' ', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', ' ', 'ž', 'Ÿ'];
    if let Ok(s) = std::str::from_utf8(d) {
        return s.to_string();
    }
    let n = name.to_ascii_lowercase();
    if n.contains("utf-8") || n.contains("utf8") {
        return String::from_utf8_lossy(d).into_owned();
    }
    d.iter()
        .map(|&b| match b {
            0x80..=0x9F => WIN[b as usize - 0x80],
            0xA4 if n.ends_with("-15") => '€',
            b => b as char,
        })
        .collect()
}

/// „=?utf-8?B?…?=“ in Kopfzeilen auflösen
pub fn words(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    let mut after = false;
    while let Some(a) = rest.find("=?") {
        let word = || {
            let mut p = rest[a + 2..].splitn(3, '?');
            let (cs, enc, tail) = (p.next()?, p.next()?, p.next()?);
            let e = tail.find("?=")?;
            let d = match enc {
                "B" | "b" => unb64(tail[..e].as_bytes()),
                "Q" | "q" => unqp(tail[..e].as_bytes(), true),
                _ => return None,
            };
            Some((charset(&d, cs), &tail[e + 2..]))
        };
        match word() {
            Some((t, tail)) => {
                // Leerraum zwischen zwei kodierten Wörtern gehört nicht zum Text
                if !(after && rest[..a].trim().is_empty()) {
                    out.push_str(&rest[..a]);
                }
                out.push_str(&t);
                rest = tail;
                after = true;
            }
            None => {
                out.push_str(&rest[..a + 2]);
                rest = &rest[a + 2..];
                after = false;
            }
        }
    }
    out.push_str(rest);
    out.chars().map(|c| if c.is_control() { ' ' } else { c }).collect()
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Attachment {
    pub name: String,
    pub data: Vec<u8>,
}

#[derive(Clone, Debug, Default)]
pub struct Mail {
    pub text: String,
    pub files: Vec<Attachment>,
    pub references: String,
    pub cc: String,
}

/// Kopfzeilen und Rumpf trennen
fn split(d: &[u8]) -> (Vec<(String, String)>, &[u8]) {
    let mut head: Vec<(String, String)> = Vec::new();
    let mut at = 0;
    while at < d.len() {
        let end = d[at..].iter().position(|b| *b == b'\n').map(|n| at + n + 1).unwrap_or(d.len());
        let line = charset(&d[at..end], "");
        let line = line.trim_end_matches(['\r', '\n']);
        at = end;
        if line.is_empty() {
            break;
        }
        if line.starts_with([' ', '\t']) {
            if let Some(l) = head.last_mut() {
                l.1.push(' ');
                l.1.push_str(line.trim_start());
            }
        } else if let Some((k, v)) = line.split_once(':') {
            head.push((k.trim().to_ascii_lowercase(), v.trim().to_string()));
        }
    }
    (head, &d[at..])
}

fn get<'a>(h: &'a [(String, String)], k: &str) -> &'a str {
    h.iter().find(|x| x.0 == k).map(|x| x.1.as_str()).unwrap_or("")
}

/// Zusatzangabe wie `boundary="…"`, auch in der Form `filename*=utf-8''a%20b`
fn param(v: &str, key: &str) -> Option<String> {
    let (mut parts, mut cur, mut quoted) = (Vec::new(), String::new(), false);
    let mut it = v.chars();
    while let Some(c) = it.next() {
        match c {
            '\\' if quoted => cur.extend(it.next()),
            '"' => quoted = !quoted,
            ';' if !quoted => parts.push(std::mem::take(&mut cur)),
            c => cur.push(c),
        }
    }
    parts.push(cur);
    let mut joined: Option<String> = None;
    for p in parts.iter().skip(1) {
        let Some((k, v)) = p.split_once('=') else { continue };
        let (k, v) = (k.trim().to_ascii_lowercase(), v.trim());
        if k == key {
            return Some(words(v));
        }
        // Auf mehrere Stücke verteilt: filename*0*=, filename*1=
        if let Some(r) = k.strip_prefix(key).filter(|r| r.starts_with('*')) {
            let text = if r.ends_with('*') {
                let t = v.rsplit_once('\'').map(|x| x.1).unwrap_or(v);
                let cs = v.split('\'').next().unwrap_or("");
                let (b, mut o, mut i) = (t.as_bytes(), Vec::new(), 0);
                while i < b.len() {
                    let h = (b[i] == b'%').then(|| b.get(i + 1..i + 3)).flatten().and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok());
                    o.push(h.unwrap_or(b[i]));
                    i += if h.is_some() { 3 } else { 1 };
                }
                charset(&o, cs)
            } else {
                v.to_string()
            };
            joined.get_or_insert_with(String::new).push_str(&text);
        }
    }
    joined
}

/// Dateiname ohne Pfad und Überraschungen
pub fn safe_name(n: &str) -> String {
    let n: String = n.rsplit(['/', '\\']).next().unwrap_or("").chars().filter(|c| !c.is_control()).collect();
    let mut n = n.trim().trim_start_matches('.').to_string();
    while n.len() > 180 {
        n.pop();
    }
    if n.is_empty() { "Anhang".into() } else { n }
}

#[derive(Default)]
struct Found {
    plain: Vec<String>,
    html: Vec<String>,
    files: Vec<Attachment>,
}

fn walk(d: &[u8], depth: u32, out: &mut Found) {
    let (h, body) = split(d);
    let ct = get(&h, "content-type");
    let kind = ct.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    if kind.starts_with("multipart/") && depth < 12 {
        if let Some(b) = param(ct, "boundary").filter(|b| !b.is_empty()) {
            let mark = format!("--{b}").into_bytes();
            let (mut at, mut start) = (0, None);
            while at < body.len() {
                let end = body[at..].iter().position(|b| *b == b'\n').map(|n| at + n + 1).unwrap_or(body.len());
                let line = body[at..end].trim_ascii_end();
                let last = line.strip_prefix(&mark[..]).is_some_and(|r| r == b"--");
                if line == &mark[..] || last {
                    if let Some(s) = start {
                        let stop = body[s..at].strip_suffix(b"\r\n").or(body[s..at].strip_suffix(b"\n")).map(|x| s + x.len()).unwrap_or(at);
                        walk(&body[s..stop.max(s)], depth + 1, out);
                    }
                    start = Some(end);
                    if last {
                        return;
                    }
                }
                at = end;
            }
            // Ende fehlt (abgeschnittene Mail): Rest trotzdem zeigen
            if let Some(s) = start.filter(|s| *s < body.len()) {
                walk(&body[s..], depth + 1, out);
            }
            return;
        }
    }
    let data = match get(&h, "content-transfer-encoding").to_ascii_lowercase().trim() {
        "base64" => unb64(body),
        "quoted-printable" => unqp(body, false),
        _ => body.to_vec(),
    };
    let disp = get(&h, "content-disposition");
    let name = param(disp, "filename").or_else(|| param(ct, "name"));
    let text = matches!(kind.as_str(), "" | "text/plain" | "text/html");
    if disp.trim_start().to_ascii_lowercase().starts_with("attachment") || name.is_some() || !text {
        let ext = match kind.as_str() {
            "image/png" => ".png",
            "image/jpeg" => ".jpg",
            "application/pdf" => ".pdf",
            "message/rfc822" => ".eml",
            "text/calendar" => ".ics",
            _ => "",
        };
        out.files.push(Attachment { name: safe_name(&name.unwrap_or(format!("Anhang{ext}"))), data });
        return;
    }
    let t = charset(&data, &param(ct, "charset").unwrap_or_default()).replace("\r\n", "\n");
    if kind == "text/html" { out.html.push(t) } else { out.plain.push(t) }
}

pub fn parse(d: &[u8]) -> Mail {
    let (h, _) = split(d);
    let mut f = Found::default();
    walk(d, 0, &mut f);
    let plain = f.plain.join("\n").trim().to_string();
    let text = if plain.is_empty() { f.html.iter().map(|h| html_text(h)).collect::<Vec<_>>().join("\n") } else { plain };
    // Steuerzeichen könnten die Anzeige stören
    let text = text.chars().filter(|c| *c == '\n' || *c == '\t' || !c.is_control()).collect();
    let mut references = format!("{} {}", get(&h, "references"), get(&h, "message-id")).split_whitespace().collect::<Vec<_>>().join(" ");
    if references.len() > 2000 {
        references = get(&h, "message-id").into();
    }
    Mail { text, files: f.files, references, cc: words(get(&h, "cc")) }
}

fn host(url: &str) -> Option<&str> {
    let r = url.trim().strip_prefix("https://").or(url.trim().strip_prefix("http://"))?;
    let h = r.split(['/', '?', '#']).next()?;
    Some(h.rsplit('@').next()?.trim_start_matches("www."))
}

/// HTML als lesbarer Text. Bilder werden nie nachgeladen; hinter Links steht, wohin sie führen
pub fn html_text(h: &str) -> String {
    let mut out = String::new();
    let mut rest = h;
    let mut link: Option<(String, usize)> = None;
    let nl = |out: &mut String, n: usize| {
        while out.ends_with(' ') {
            out.pop();
        }
        while !out.is_empty() && !out.ends_with(&"\n".repeat(n)) {
            out.push('\n');
        }
    };
    while !rest.is_empty() {
        let Some(a) = rest.find('<') else {
            push_text(&mut out, rest);
            break;
        };
        push_text(&mut out, &rest[..a]);
        rest = &rest[a..];
        if rest.starts_with("<!--") {
            rest = rest.find("-->").map(|e| &rest[e + 3..]).unwrap_or("");
            continue;
        }
        let Some(e) = rest.find('>') else { break };
        let tag = &rest[1..e];
        rest = &rest[e + 1..];
        let name: String = tag.trim_start_matches('/').chars().take_while(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_lowercase();
        let close = tag.starts_with('/');
        match name.as_str() {
            "style" | "script" | "head" | "title" if !close => {
                let end = format!("</{name}");
                let low = rest.to_ascii_lowercase();
                rest = low.find(&end).map(|i| &rest[i..]).unwrap_or("");
            }
            "br" => out.push('\n'),
            "p" | "h1" | "h2" | "h3" | "h4" | "table" | "ul" | "ol" | "blockquote" => nl(&mut out, 2),
            "div" | "tr" => nl(&mut out, 1),
            "li" if !close => {
                nl(&mut out, 1);
                out.push_str("• ");
            }
            "hr" => {
                nl(&mut out, 1);
                out.push_str("————\n");
            }
            "a" if !close => {
                let low = tag.to_ascii_lowercase();
                let href = low.find("href=").map(|i| tag[i + 5..].trim_start()).map(|v| match v.chars().next() {
                    Some(q @ ('"' | '\'')) => v[1..].split(q).next().unwrap_or(""),
                    _ => v.split_whitespace().next().unwrap_or(""),
                });
                link = href.map(|h| (entities(h), out.len()));
            }
            "a" => {
                if let Some((to, at)) = link.take() {
                    let shown = out.get(at..).unwrap_or("").trim().to_string();
                    if let Some(h) = host(&to).filter(|h| !shown.is_empty() && !shown.contains(*h)) {
                        out.push_str(&format!(" [{h}]"));
                    }
                }
            }
            _ => {}
        }
    }
    let mut lines: Vec<&str> = Vec::new();
    for l in out.lines().map(str::trim) {
        if !(l.is_empty() && lines.last().is_none_or(|p| p.is_empty())) {
            lines.push(l);
        }
    }
    lines.join("\n").trim().to_string()
}

fn push_text(out: &mut String, t: &str) {
    for c in entities(t).chars() {
        let c = if c.is_whitespace() { ' ' } else { c };
        // Unsichtbare Füllzeichen aus Werbemails
        if matches!(c, '\u{200B}'..='\u{200F}' | '\u{FEFF}' | '\u{AD}' | '\u{34F}') || c == ' ' && (out.is_empty() || out.ends_with([' ', '\n'])) {
            continue;
        }
        out.push(c);
    }
}

fn entities(t: &str) -> String {
    let mut out = String::with_capacity(t.len());
    let mut rest = t;
    while let Some(a) = rest.find('&') {
        out.push_str(&rest[..a]);
        rest = &rest[a..];
        let e = rest.bytes().take(12).position(|b| b == b';');
        let c = e.and_then(|e| match &rest[1..e] {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "nbsp" => Some(' '),
            "auml" => Some('ä'),
            "ouml" => Some('ö'),
            "uuml" => Some('ü'),
            "Auml" => Some('Ä'),
            "Ouml" => Some('Ö'),
            "Uuml" => Some('Ü'),
            "szlig" => Some('ß'),
            "euro" => Some('€'),
            "ndash" => Some('–'),
            "mdash" => Some('—'),
            "hellip" => Some('…'),
            "bdquo" => Some('„'),
            "ldquo" => Some('“'),
            "rdquo" => Some('”'),
            "lsquo" => Some('‘'),
            "rsquo" => Some('’'),
            "laquo" => Some('«'),
            "raquo" => Some('»'),
            "copy" => Some('©'),
            "reg" => Some('®'),
            "bull" => Some('•'),
            "middot" => Some('·'),
            "zwnj" | "shy" => Some('\u{200B}'),
            n => n.strip_prefix('#').and_then(|n| n.strip_prefix(['x', 'X']).map(|h| u32::from_str_radix(h, 16).ok()).unwrap_or_else(|| n.parse().ok())).and_then(char::from_u32),
        });
        match (c, e) {
            (Some(c), Some(e)) => {
                out.push(c);
                rest = &rest[e + 1..];
            }
            _ => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out + rest
}

// ---------------------------------------------------------------- Schreiben

/// Text für eine Kopfzeile; Umlaute kodiert, Zeilenumbrüche unmöglich
fn header(s: &str) -> String {
    let s: String = s.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    if s.is_ascii() && s.len() < 70 {
        return s;
    }
    let (mut out, mut cur) = (Vec::new(), String::new());
    for c in s.chars() {
        if cur.len() + c.len_utf8() > 42 {
            out.push(std::mem::take(&mut cur));
        }
        cur.push(c);
    }
    out.push(cur);
    out.iter().map(|w| format!("=?utf-8?B?{}?=", b64(w.as_bytes()))).collect::<Vec<_>>().join("\r\n ")
}

fn qp(t: &str) -> String {
    let mut out = String::new();
    for line in t.replace("\r\n", "\n").split('\n') {
        let b = line.as_bytes();
        let mut n = 0;
        for (i, &c) in b.iter().enumerate() {
            let raw = (33..=126).contains(&c) && c != b'=' || (c == b' ' || c == b'\t') && i + 1 < b.len();
            let len = if raw { 1 } else { 3 };
            if n + len > 75 {
                out.push_str("=\r\n");
                n = 0;
            }
            if raw { out.push(c as char) } else { out.push_str(&format!("={c:02X}")) }
            n += len;
        }
        out.push_str("\r\n");
    }
    out
}

/// „Kim <kim@x.de>, a@b.de“ → Adressen; Err nennt die unbrauchbare
pub fn addresses(s: &str) -> Result<Vec<String>, String> {
    let (mut parts, mut cur, mut q) = (Vec::new(), String::new(), false);
    for c in s.chars() {
        match c {
            '"' => {
                q = !q;
                cur.push(c);
            }
            ',' | ';' if !q => parts.push(std::mem::take(&mut cur)),
            c => cur.push(c),
        }
    }
    parts.push(cur);
    let mut out = Vec::new();
    for p in parts.iter().map(|p| p.trim()).filter(|p| !p.is_empty()) {
        let a = match (p.rfind('<'), p.ends_with('>')) {
            (Some(i), true) => &p[i + 1..p.len() - 1],
            _ => p,
        };
        let ok = a.len() < 250 && a.split_once('@').is_some_and(|(l, d)| !l.is_empty() && d.contains('.') && !d.starts_with('.') && !d.ends_with('.') && !d.contains('@')) && a.chars().all(|c| c.is_ascii_graphic() && !matches!(c, '<' | '>' | '(' | ')' | ',' | ';' | ':' | '"' | '\\' | '[' | ']'));
        if !ok {
            return Err(format!("„{p}“ ist keine gültige Adresse"));
        }
        out.push(a.to_string());
    }
    Ok(out)
}

#[derive(Clone, Default, Debug)]
pub struct Draft {
    pub name: String,
    pub from: String,
    pub to: Vec<String>,
    pub subject: String,
    pub text: String,
    pub reply: String,
    pub files: Vec<Attachment>,
}

pub fn build(d: &Draft, date: &str, token: &str) -> Vec<u8> {
    let name = d.name.replace(['"', '\\', '<', '>'], "");
    let from = if name.trim().is_empty() { d.from.clone() } else if name.is_ascii() { format!("\"{}\" <{}>", header(name.trim()), d.from) } else { format!("{} <{}>", header(name.trim()), d.from) };
    let domain = d.from.rsplit('@').next().unwrap_or("localhost");
    let mut m = format!("Date: {date}\r\nFrom: {from}\r\nTo: {}\r\nSubject: {}\r\nMessage-ID: <{token}@{domain}>\r\n", d.to.join(",\r\n "), header(&d.subject));
    let ids: Vec<&str> = d.reply.split_whitespace().filter(|i| i.starts_with('<') && i.ends_with('>') && i.is_ascii()).collect();
    if let Some(last) = ids.last() {
        m += &format!("In-Reply-To: {last}\r\nReferences: {}\r\n", ids.join("\r\n "));
    }
    m += "MIME-Version: 1.0\r\n";
    let body = format!("Content-Type: text/plain; charset=utf-8\r\nContent-Transfer-Encoding: quoted-printable\r\n\r\n{}", qp(&d.text));
    if d.files.is_empty() {
        return (m + &body).into_bytes();
    }
    let b = format!("=_{token}");
    m += &format!("Content-Type: multipart/mixed; boundary=\"{b}\"\r\n\r\n--{b}\r\n{body}");
    for f in &d.files {
        let n: String = safe_name(&f.name).bytes().map(|c| if c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-' | b'_') { (c as char).to_string() } else { format!("%{c:02X}") }).collect();
        m += &format!("--{b}\r\nContent-Type: application/octet-stream\r\nContent-Transfer-Encoding: base64\r\nContent-Disposition: attachment; filename*=utf-8''{n}\r\n\r\n");
        let e = b64(&f.data);
        for l in e.as_bytes().chunks(76) {
            m += std::str::from_utf8(l).unwrap_or("");
            m += "\r\n";
        }
    }
    (m + &format!("--{b}--\r\n")).into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kopfzeilen() {
        assert_eq!(words("=?UTF-8?Q?Gr=C3=BC=C3=9Fe_aus?= =?utf-8?B?IEvDtmxu?= ok"), "Grüße aus Köln ok");
        assert_eq!(words("=?iso-8859-1?Q?M=FCller?= <a@b.de>"), "Müller <a@b.de>");
        assert_eq!(words("2 =? 3"), "2 =? 3");
        for t in ["kurz", "Ärger im Büro – ganz lange Überschrift mit vielen Wörtern und Umlauten äöü", "a\r\nBcc: boese@x.de"] {
            let h = header(t);
            assert_eq!(words(&h.replace("\r\n ", " ")), t.replace(['\r', '\n'], " "));
            assert!(h.split("\r\n").skip(1).all(|l| l.starts_with(' ')), "keine fremde Kopfzeile");
        }
        assert_eq!(param("attachment; filename=\"a; b.pdf\"", "filename").unwrap(), "a; b.pdf");
        assert_eq!(param("attachment; filename*=utf-8''%C3%BCber%20uns.txt", "filename").unwrap(), "über uns.txt");
        assert_eq!([safe_name("../../.bashrc"), safe_name("C:\\x\\y.txt"), safe_name("..")], ["bashrc", "y.txt", "Anhang"]);
        assert_eq!(addresses("Kim <kim@x.de>, \"A, B\" <ab@c.org>; z@y.com").unwrap(), ["kim@x.de", "ab@c.org", "z@y.com"]);
        for bad in ["kim", "a@b", "a b@c.de", "a@b.de>\r\nDATA", "<a@b.de"] {
            assert!(addresses(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn hin_und_zurueck() {
        let d = Draft {
            name: "Jörg".into(),
            from: "j@x.de".into(),
            to: vec!["a@b.de".into(), "c@d.de".into()],
            subject: "Grüße".into(),
            text: "Hallo = Welt,\n.ein Punkt am Anfang \nund eine sehr lange Zeile mit Umlauten äöüß, die ganz sicher umbrochen werden muss, weil sie zu lang ist.".into(),
            reply: "<1@x> kaputt <2@x>".into(),
            files: vec![Attachment { name: "Bild ä.png".into(), data: (0..=255).collect() }],
        };
        let raw = build(&d, "Sun, 20 Dec 2026 12:00:00 +0100", "abc");
        let s = String::from_utf8(raw.clone()).unwrap();
        assert!(s.contains("In-Reply-To: <2@x>\r\n") && s.lines().all(|l| l.len() < 200 && l.is_ascii()));
        let m = parse(&raw);
        assert_eq!(m.text, d.text);
        assert_eq!(m.files, d.files);
        assert_eq!(m.references, "<1@x> <2@x> <abc@x.de>");
        let m = parse(&build(&Draft { files: vec![], ..d.clone() }, "", "t"));
        assert_eq!(m.text, d.text);
    }

    #[test]
    fn html_und_kaputtes() {
        let h = "<html><head><style>p{}</style></head><body><p>Hallo&nbsp;Kim,</p><div>dein <b>Paket</b> ist da.<br>Gr&uuml;&szlig;e</div><ul><li>Eins<li>Zwei</ul><a href=\"https://boese.example/x\">paypal.com</a> <a href='https://x.de/a'>x.de</a><img src=https://track/></body></html>";
        assert_eq!(html_text(h), "Hallo Kim,\n\ndein Paket ist da.\nGrüße\n\n• Eins\n• Zwei\n\npaypal.com [boese.example] x.de");
        let m = parse(b"Content-Type: multipart/alternative; boundary=x\n\n--x\nContent-Type: text/plain; charset=iso-8859-1\n\nK\xF6ln\n--x\nContent-Type: text/html\n\n<p>nein</p>\n");
        assert_eq!(m.text, "Köln");
        for junk in [&b""[..], b"\xFF\xFE", b"Content-Type: multipart/mixed; boundary=\"\"\n\nx", b"Content-Type: multipart/mixed; boundary=x\n\n--x", b"a: =?x?Q?", b"<", b"Content-Type: text/html\n\n<a href=&#xFFFFFFFF;>&#;&"] {
            parse(junk);
            html_text(&String::from_utf8_lossy(junk));
        }
    }
}
