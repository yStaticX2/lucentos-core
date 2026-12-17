//! Anbindung an die Claude-Schnittstelle (Messages API, gestreamt über Server-Sent Events).

use lucent_ui::json::Json;
use std::sync::mpsc::{channel, Receiver, Sender};

pub const MODEL: &str = "claude-opus-5-5";
const URL: &str = "https://api.anthropic.com/v1/messages";

/// Meldungen aus dem Hintergrund-Thread
pub enum Ev {
    /// Neuer Antworttext
    Text(String),
    /// Claude denkt nach
    Thinking,
    /// Claude ruft gleich ein Werkzeug auf (Name)
    Tool(String),
    /// Antwort fertig
    Done(Turn),
    /// Fehler (HTTP-Status oder 0) und Meldung
    Error(u16, String),
}

pub struct Turn {
    /// Inhaltsblöcke wie empfangen (für den Verlauf, unverändert inkl. Denkblöcke)
    pub content: Vec<Json>,
    pub stop: String,
}

impl Turn {
    /// Blöcke für den Verlauf: nach einem Wechsel auf das Rückfallmodell mitten in der Antwort
    /// werden Denk- und Werkzeugblöcke vor der letzten Wechselmarke weggelassen.
    pub fn history_content(&self) -> Vec<Json> {
        let last_fb = self.content.iter().rposition(|b| b.str("type") == Some("fallback"));
        self.content
            .iter()
            .enumerate()
            .filter(|(i, b)| match last_fb {
                Some(f) if *i < f => !matches!(b.str("type"), Some("thinking") | Some("redacted_thinking") | Some("tool_use")),
                _ => true,
            })
            .map(|(_, b)| b.clone())
            .collect()
    }

    /// Werkzeugaufrufe (nach der letzten Wechselmarke)
    pub fn tool_calls(&self) -> Vec<&Json> {
        let from = self.content.iter().rposition(|b| b.str("type") == Some("fallback")).map(|f| f + 1).unwrap_or(0);
        self.content[from..].iter().filter(|b| b.str("type") == Some("tool_use")).collect()
    }
}

/// Anfrage im Hintergrund starten
pub fn start(key: String, system: String, tools: Json, messages: Vec<Json>) -> Receiver<Ev> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        if let Err((code, msg)) = run(&key, system, tools, messages, &tx) {
            let _ = tx.send(Ev::Error(code, msg));
        }
    });
    rx
}

fn request_body(system: String, tools: Json, messages: Vec<Json>) -> String {
    Json::obj(vec![
        ("model", Json::s(MODEL)),
        ("max_tokens", Json::Num(64000.0)),
        ("stream", Json::Bool(true)),
        // Automatisches Zwischenspeichern des Verlaufs (günstiger und schneller bei langen Chats)
        ("cache_control", Json::obj(vec![("type", Json::s("ephemeral"))])),
        ("thinking", Json::obj(vec![("type", Json::s("adaptive"))])),
        ("output_config", Json::obj(vec![("effort", Json::s("low"))])),
        // Lehnt ein Sicherheitsfilter ab, übernimmt automatisch ein passendes anderes Modell
        ("fallbacks", Json::s("default")),
        ("system", Json::s(&system)),
        ("tools", tools),
        ("messages", Json::Arr(messages)),
    ])
    .dump()
}

fn run(key: &str, system: String, tools: Json, messages: Vec<Json>, tx: &Sender<Ev>) -> Result<(), (u16, String)> {
    let roots = lucent_crypto::x509::Roots::load(lucent_fetch::ROOTS);
    let body = request_body(system, tools, messages);
    let headers = [
        ("content-type", "application/json"),
        ("accept", "text/event-stream"),
        ("x-api-key", key),
        ("anthropic-version", "2026-10-21"),
        ("anthropic-beta", "server-side-fallback-2026-07-01"),
    ];
    let mut b = lucent_fetch::post(URL, &roots, &headers, body.as_bytes()).map_err(|(code, text)| (code, error_text(code, &text)))?;
    let mut s = Stream::default();
    let mut line = String::new();
    let mut data = String::new();
    loop {
        let more = b.read_line(&mut line).map_err(|e| (0, format!("Verbindung abgebrochen: {e}")))?;
        if !more {
            break;
        }
        if let Some(d) = line.strip_prefix("data:") {
            data.push_str(d.trim_start());
            continue;
        }
        if line.is_empty() && !data.is_empty() {
            let ev = Json::parse(&data).map_err(|e| (0, format!("Unlesbare Antwort: {e}")))?;
            data.clear();
            if s.event(&ev, tx)? {
                break;
            }
        }
    }
    let stop = s.stop.clone().ok_or((0, "Antwort brach vorzeitig ab".to_string()))?;
    let _ = tx.send(Ev::Done(Turn { content: s.blocks.into_iter().flatten().collect(), stop }));
    Ok(())
}

#[derive(Default)]
struct Stream {
    blocks: Vec<Option<Json>>,
    partial: Vec<String>,
    stop: Option<String>,
}

impl Stream {
    /// Ein Ereignis verarbeiten; true = Nachricht beendet
    fn event(&mut self, ev: &Json, tx: &Sender<Ev>) -> Result<bool, (u16, String)> {
        let idx = match ev.get("index") {
            Some(Json::Num(n)) => *n as usize,
            _ => 0,
        };
        match ev.str("type").unwrap_or("") {
            "content_block_start" => {
                let Some(cb) = ev.get("content_block") else { return Ok(false) };
                if self.blocks.len() <= idx {
                    self.blocks.resize(idx + 1, None);
                    self.partial.resize(idx + 1, String::new());
                }
                match cb.str("type") {
                    Some("thinking") | Some("redacted_thinking") => {
                        let _ = tx.send(Ev::Thinking);
                    }
                    Some("tool_use") => {
                        let _ = tx.send(Ev::Tool(cb.str("name").unwrap_or("").to_string()));
                    }
                    Some("text") => {
                        if let Some(t) = cb.str("text").filter(|t| !t.is_empty()) {
                            let _ = tx.send(Ev::Text(t.to_string()));
                        }
                    }
                    _ => {}
                }
                self.blocks[idx] = Some(cb.clone());
            }
            "content_block_delta" => {
                let (Some(d), Some(Some(block))) = (ev.get("delta"), self.blocks.get_mut(idx)) else { return Ok(false) };
                let append = |block: &mut Json, key: &str, add: &str| {
                    let old = block.str(key).unwrap_or("").to_string();
                    block.set(key, Json::Str(old + add));
                };
                match d.str("type").unwrap_or("") {
                    "text_delta" => {
                        let t = d.str("text").unwrap_or("");
                        append(block, "text", t);
                        let _ = tx.send(Ev::Text(t.to_string()));
                    }
                    "thinking_delta" => append(block, "thinking", d.str("thinking").unwrap_or("")),
                    "signature_delta" => block.set("signature", Json::s(d.str("signature").unwrap_or(""))),
                    "input_json_delta" => self.partial[idx].push_str(d.str("partial_json").unwrap_or("")),
                    _ => {}
                }
            }
            "content_block_stop" => {
                if let Some(Some(block)) = self.blocks.get_mut(idx) {
                    if block.str("type") == Some("tool_use") {
                        let p = self.partial[idx].trim();
                        // Ungültige Eingaben (z. B. abgeschnitten) als null kennzeichnen – der Aufrufer meldet den Fehler zurück
                        let input = if p.is_empty() { Json::Obj(vec![]) } else { Json::parse(p).unwrap_or(Json::Null) };
                        block.set("input", input);
                    }
                }
            }
            "message_delta" => {
                if let Some(r) = ev.get("delta").and_then(|d| d.str("stop_reason")) {
                    self.stop = Some(r.to_string());
                }
            }
            "message_stop" => return Ok(true),
            "error" => {
                let msg = ev.get("error").and_then(|e| e.str("message")).unwrap_or("Unbekannter Fehler");
                let kind = ev.get("error").and_then(|e| e.str("type")).unwrap_or("");
                let text = if kind == "overloaded_error" { "Claude ist gerade überlastet – bitte gleich noch einmal versuchen.".to_string() } else { msg.to_string() };
                return Err((0, text));
            }
            _ => {}
        }
        Ok(false)
    }
}

/// Fehlermeldung des Servers verständlich machen
fn error_text(code: u16, body: &str) -> String {
    let msg = Json::parse(body).ok().and_then(|j| j.get("error").and_then(|e| e.str("message")).map(|s| s.to_string()));
    match code {
        0 => format!("Keine Verbindung: {body}"),
        401 => "Der API-Schlüssel wurde abgelehnt.".into(),
        402 | 403 => format!("Zugriff verweigert: {}", msg.unwrap_or_default()),
        429 => "Zu viele Anfragen – bitte kurz warten.".into(),
        529 => "Claude ist gerade überlastet – bitte gleich noch einmal versuchen.".into(),
        _ => format!("Fehler {code}: {}", msg.unwrap_or_else(|| body.chars().take(200).collect())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stream_zusammensetzen() {
        let (tx, rx) = channel();
        let mut s = Stream::default();
        let evs = [
            r#"{"type":"message_start","message":{"id":"m"}}"#,
            r#"{"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":""}}"#,
            r#"{"type":"content_block_delta","index":0,"delta":{"type":"signature_delta","signature":"sig"}}"#,
            r#"{"type":"content_block_stop","index":0}"#,
            r#"{"type":"content_block_start","index":1,"content_block":{"type":"text","text":""}}"#,
            r#"{"type":"content_block_delta","index":1,"delta":{"type":"text_delta","text":"Hal"}}"#,
            r#"{"type":"content_block_delta","index":1,"delta":{"type":"text_delta","text":"lo"}}"#,
            r#"{"type":"content_block_stop","index":1}"#,
            r#"{"type":"content_block_start","index":2,"content_block":{"type":"tool_use","id":"t1","name":"systeminfo","input":{}}}"#,
            r#"{"type":"content_block_delta","index":2,"delta":{"type":"input_json_delta","partial_json":"{\"a\":"}}"#,
            r#"{"type":"content_block_delta","index":2,"delta":{"type":"input_json_delta","partial_json":"1}"}}"#,
            r#"{"type":"content_block_stop","index":2}"#,
            r#"{"type":"message_delta","delta":{"stop_reason":"tool_use"}}"#,
            r#"{"type":"message_stop"}"#,
        ];
        let mut done = false;
        for e in evs {
            done = s.event(&Json::parse(e).unwrap(), &tx).unwrap();
        }
        assert!(done);
        let t = Turn { content: s.blocks.into_iter().flatten().collect(), stop: s.stop.unwrap() };
        assert_eq!(t.content[0].str("signature"), Some("sig"));
        assert_eq!(t.content[1].str("text"), Some("Hallo"));
        assert_eq!(t.tool_calls()[0].get("input").unwrap().dump(), r#"{"a":1}"#);
        let texts: Vec<String> = rx.try_iter().filter_map(|e| if let Ev::Text(t) = e { Some(t) } else { None }).collect();
        assert_eq!(texts.concat(), "Hallo");
    }

    #[test]
    fn rueckfall_verlauf() {
        let c = |s: &str| Json::parse(s).unwrap();
        let t = Turn {
            content: vec![c(r#"{"type":"thinking","thinking":"","signature":"x"}"#), c(r#"{"type":"text","text":"Teil"}"#), c(r#"{"type":"fallback","model":"y"}"#), c(r#"{"type":"text","text":"Rest"}"#)],
            stop: "end_turn".into(),
        };
        let h = t.history_content();
        assert_eq!(h.len(), 3);
        assert_eq!(h[0].str("type"), Some("text"));
    }
}
