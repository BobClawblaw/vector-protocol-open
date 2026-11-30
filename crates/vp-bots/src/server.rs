//! A minimal OpenAI-compatible HTTP server for the baseline bots:
//! `GET /v1/models` and `POST /v1/chat/completions`, streamed (server-sent
//! events, the bot's decision trace as `reasoning_content`, then the orders as
//! `content`) or not. The arena talks to it exactly as it talks to a model.
//!
//! The observation is read from the last user message; the system prompt and
//! sampling settings are accepted and ignored. A bot spends no tokens, so the
//! usage it reports is zero.
//!
//! `serve_with` serves any other player the same way: the viewer's play mode
//! answers its human seat's requests with the orders the player gives.

use crate::bots;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use vp_protocol::text;

/// One reply: the reasoning streamed as `reasoning_content`, then the orders
/// document as `content`.
pub struct Reply {
    pub thinking: String,
    pub content: String,
}

/// Turns (model id, last user message) into a reply. It may block for as long
/// as it likes: the arena waits for every seat.
pub type Decide = dyn Fn(&str, &str) -> Reply + Send + Sync;

/// Serves the baseline bots until the listener fails, one thread per connection.
pub fn serve(listener: TcpListener) {
    serve_with(
        listener,
        bots::MODELS.iter().map(|m| m.to_string()).collect(),
        Arc::new(bot_reply),
    );
}

/// Serves `models`, each answered by `decide`, until the listener fails.
/// Other players (the viewer's human seat) are served this way too.
pub fn serve_with(listener: TcpListener, models: Vec<String>, decide: Arc<Decide>) {
    let models = Arc::new(models);
    for stream in listener.incoming().flatten() {
        let (models, decide) = (models.clone(), decide.clone());
        std::thread::spawn(move || {
            let _ = handle(stream, &models, &*decide);
        });
    }
}

/// A baseline bot's reply to an observation.
fn bot_reply(model: &str, prompt: &str) -> Reply {
    // An unreadable observation is answered, not refused: the bot says why
    // and gives no orders, as a model would.
    match text::parse(prompt) {
        Ok(seen) => {
            // only game-ai can be missing: its doctrine files may not be there
            let d = bots::decide(model, &seen).unwrap_or_else(|| bots::Decision {
                thoughts: vec!["unavailable: doctrine.json or roster.json not found".into()],
                orders: vp_protocol::Orders::default(),
            });
            Reply {
                thinking: d.thoughts.join("\n"),
                content: serde_json::to_string(&d.orders).expect("orders serialise"),
            }
        }
        Err(e) => Reply {
            thinking: format!("cannot read the observation: {e}"),
            content: json!({"intent": "cannot read the observation", "commands": []}).to_string(),
        },
    }
}

struct Request {
    method: String,
    path: String,
    body: Vec<u8>,
}

fn read_request(stream: &TcpStream) -> std::io::Result<Request> {
    let mut r = BufReader::new(stream);
    let mut line = String::new();
    r.read_line(&mut line)?;
    let mut parts = line.split_whitespace();
    let method = parts.next().unwrap_or("").to_string();
    let path = parts.next().unwrap_or("").to_string();
    let mut length = 0usize;
    loop {
        let mut h = String::new();
        if r.read_line(&mut h)? == 0 || h == "\r\n" || h == "\n" {
            break;
        }
        if let Some((k, v)) = h.split_once(':')
            && k.trim().eq_ignore_ascii_case("content-length")
        {
            length = v.trim().parse().unwrap_or(0);
        }
    }
    let mut body = vec![0; length];
    r.read_exact(&mut body)?;
    Ok(Request { method, path, body })
}

fn respond(mut stream: TcpStream, status: &str, body: &Value) -> std::io::Result<()> {
    let text = body.to_string();
    write!(
        stream,
        "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{text}",
        text.len()
    )
}

fn error(stream: TcpStream, status: &str, message: &str) -> std::io::Result<()> {
    respond(
        stream,
        status,
        &json!({"error": {"message": message, "type": "invalid_request_error"}}),
    )
}

fn handle(stream: TcpStream, models: &[String], decide: &Decide) -> std::io::Result<()> {
    let req = read_request(&stream)?;
    let path = req.path.trim_end_matches('/');
    match (req.method.as_str(), path) {
        ("GET", "/v1/models") => respond(
            stream,
            "200 OK",
            &json!({
                "object": "list",
                "data": models.iter().map(|m| json!({
                    "id": m, "object": "model", "owned_by": "vector-protocol"
                })).collect::<Vec<_>>(),
            }),
        ),
        ("POST", "/v1/chat/completions") => chat(stream, &req.body, models, decide),
        _ => error(
            stream,
            "404 Not Found",
            &format!("no route {} {}", req.method, req.path),
        ),
    }
}

/// The text of the last user message (a string or an array of text parts).
fn last_user_text(body: &Value) -> Option<String> {
    let m = body["messages"]
        .as_array()?
        .iter()
        .rev()
        .find(|m| m["role"] == "user")?;
    match &m["content"] {
        Value::String(s) => Some(s.clone()),
        Value::Array(parts) => Some(
            parts
                .iter()
                .filter_map(|p| p["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n"),
        ),
        _ => None,
    }
}

fn chat(
    mut stream: TcpStream,
    raw: &[u8],
    models: &[String],
    decide: &Decide,
) -> std::io::Result<()> {
    let Ok(body) = serde_json::from_slice::<Value>(raw) else {
        return error(stream, "400 Bad Request", "body is not JSON");
    };
    let model = body["model"].as_str().unwrap_or("").to_string();
    if !models.contains(&model) {
        return error(
            stream,
            "404 Not Found",
            &format!("no model {model:?}; this server has {models:?}"),
        );
    }
    let Some(prompt) = last_user_text(&body) else {
        return error(stream, "400 Bad Request", "no user message");
    };
    let Reply { thinking, content } = decide(&model, &prompt);
    let id = "chatcmpl-vp-bots";
    let usage = json!({"prompt_tokens": 0, "completion_tokens": 0, "total_tokens": 0});
    if body["stream"].as_bool().unwrap_or(false) {
        write!(
            stream,
            "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncache-control: no-cache\r\nconnection: close\r\n\r\n"
        )?;
        let chunk = |delta: Value, finish: Value| {
            json!({
                "id": id, "object": "chat.completion.chunk", "model": model,
                "choices": [{"index": 0, "delta": delta, "finish_reason": finish}],
            })
        };
        let mut events = vec![chunk(json!({"role": "assistant"}), Value::Null)];
        for line in thinking.lines() {
            events.push(chunk(
                json!({"reasoning_content": format!("{line}\n")}),
                Value::Null,
            ));
        }
        events.push(chunk(json!({"content": content}), Value::Null));
        events.push(chunk(json!({}), json!("stop")));
        if body["stream_options"]["include_usage"].as_bool() == Some(true) {
            events.push(json!({
                "id": id, "object": "chat.completion.chunk", "model": model,
                "choices": [], "usage": usage,
            }));
        }
        for e in events {
            write!(stream, "data: {e}\n\n")?;
        }
        write!(stream, "data: [DONE]\n\n")?;
        stream.flush()
    } else {
        respond(
            stream,
            "200 OK",
            &json!({
                "id": id, "object": "chat.completion", "model": model,
                "choices": [{
                    "index": 0,
                    "message": {"role": "assistant", "content": content, "reasoning_content": thinking},
                    "finish_reason": "stop",
                }],
                "usage": usage,
            }),
        )
    }
}
