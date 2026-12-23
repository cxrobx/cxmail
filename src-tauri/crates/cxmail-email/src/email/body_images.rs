//! Pictures in an outgoing body.
//!
//! The composer, a quoted reply and a signature all hold body pictures as
//! `<img src="data:…;base64,…">`, because that is what the parser turns a
//! received `cid:` picture into and what the editor can show. A `data:` picture
//! must not go out like that: Gmail and Outlook strip it and the reader sees a
//! broken image. Every message builder therefore passes its HTML through
//! [`html_part`], which moves each picture into a `multipart/related` part and
//! points the body at it by Content-ID. Opening the draft again reverses it
//! (`parser::parse_message`).

use base64::Engine;
use mail_builder::headers::content_type::ContentType;
use mail_builder::mime::MimePart;
use regex::{Captures, Regex};
use std::sync::OnceLock;

fn data_image_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r#"(?i)(<img\b[^>]*?\ssrc\s*=\s*)(?:"data:(image/[a-z0-9.+-]+);base64,([^"]+)"|'data:(image/[a-z0-9.+-]+);base64,([^']+)')"#,
        )
        .expect("valid data image regex")
    })
}

/// The HTML body as a MIME part, with its embedded pictures as real parts.
/// Assign it to `MessageBuilder::html_body`: the builder then nests it inside
/// `multipart/alternative` and `multipart/mixed` as usual. HTML without
/// embedded pictures stays a plain `text/html` part. A `data:` value that isn't
/// valid base64 is left as it was.
pub fn html_part(html: &str) -> MimePart<'static> {
    // (content id, content type, bytes); the same picture used twice is sent once.
    let mut images: Vec<(String, String, Vec<u8>)> = Vec::new();
    let body = data_image_regex().replace_all(html, |c: &Captures<'_>| {
        let (kind, encoded) = match (c.get(2), c.get(3)) {
            (Some(kind), Some(data)) => (kind.as_str(), data.as_str()),
            _ => (&c[4], &c[5]),
        };
        let encoded: String = encoded.chars().filter(|ch| !ch.is_ascii_whitespace()).collect();
        let Some(bytes) = base64::engine::general_purpose::STANDARD
            .decode(encoded)
            .ok()
            .filter(|bytes| !bytes.is_empty())
        else {
            return c[0].to_string();
        };
        let kind = kind.to_ascii_lowercase();
        let known = images.iter().position(|(_, k, b)| *k == kind && *b == bytes);
        let index = known.unwrap_or_else(|| {
            images.push((format!("{}@cxmail.app", uuid::Uuid::new_v4().simple()), kind, bytes));
            images.len() - 1
        });
        format!("{}\"cid:{}\"", &c[1], images[index].0)
    });
    let text = MimePart::new("text/html", body.into_owned());
    if images.is_empty() {
        return text;
    }
    let mut parts = vec![text];
    for (n, (cid, kind, bytes)) in images.into_iter().enumerate() {
        // Named, so a mail app that lists the parts doesn't call it "noname".
        let extension = match kind.trim_start_matches("image/") {
            "jpeg" => "jpg".to_string(),
            "svg+xml" => "svg".to_string(),
            other => other.to_string(),
        };
        let name = format!("image-{}.{extension}", n + 1);
        let mut part =
            MimePart::new(ContentType::new(kind).attribute("name", name.clone()), bytes).cid(cid);
        part.headers.push((
            "Content-Disposition".into(),
            ContentType::new("inline").attribute("filename", name).into(),
        ));
        parts.push(part);
    }
    MimePart::new("multipart/related", parts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::email::parser;
    use mail_builder::MessageBuilder;
    use mail_parser::MimeHeaders;

    const PNG: &str = "iVBORw0KGgo=";

    fn build(html: &str, text: Option<&str>, file: bool) -> Vec<u8> {
        let mut m = MessageBuilder::new().from("a@example.com").to("b@example.com").subject("Pictures");
        m.html_body = Some(html_part(html));
        if let Some(text) = text {
            m = m.text_body(text.to_string());
        }
        if file {
            m = m.attachment("image/png", "photo.png", vec![7u8, 8, 9]);
        }
        m.write_to_vec().unwrap()
    }

    #[test]
    fn a_body_picture_goes_out_as_a_related_part_not_a_data_uri() {
        let raw = build(&format!(r#"<p>See <img alt="x" src="data:image/png;base64,{PNG}" width="5"></p>"#), Some("See"), true);
        let wire = String::from_utf8(raw.clone()).unwrap();
        assert!(!wire.contains("data:image"), "{wire}");
        let message = mail_parser::MessageParser::default().parse(&raw).unwrap();
        let types: Vec<String> = message.parts.iter()
            .map(|p| p.content_type().map(|c| format!("{}/{}", c.ctype(), c.subtype().unwrap_or(""))).unwrap_or_default())
            .collect();
        assert_eq!(types, ["multipart/mixed", "multipart/alternative", "text/plain", "multipart/related", "text/html", "image/png", "image/png"]);
        let cid = message.parts[5].content_id().unwrap();
        assert!(message.body_html(0).unwrap().contains(&format!(r#"<img alt="x" src="cid:{cid}" width="5">"#)));
        assert_eq!(message.parts[5].contents(), base64::engine::general_purpose::STANDARD.decode(PNG).unwrap());
    }

    #[test]
    fn reopening_restores_the_picture_and_keeps_only_the_file_as_a_file() {
        let html = format!(r#"<p>See <img src="data:image/png;base64,{PNG}"></p>"#);
        let raw = build(&html, None, true);
        let parsed = parser::parse_message(&raw);
        assert!(parsed.sanitized_html.unwrap().contains(&format!("data:image/png;base64,{PNG}")));
        let listed: Vec<_> = parsed.attachments.iter().filter(|a| !a.is_inline).map(|a| a.filename.clone().unwrap()).collect();
        let loaded: Vec<_> = parser::extract_all_attachments(&raw).into_iter().filter(|a| !a.3).map(|a| a.0).collect();
        assert_eq!(listed, ["photo.png"]);
        assert_eq!(loaded, listed);
    }

    #[test]
    fn repeats_quotes_and_bad_data_are_handled() {
        let raw = build(&format!(
            "<img src='data:image/png;base64,{PNG}'><IMG SRC=\"DATA:image/PNG;base64,{PNG}\"><img src=\"data:image/gif;base64,R0lGODlh\"><img src=\"data:image/png;base64,@@\"><img src=\"https://example.com/a.png\">"
        ), None, false);
        let message = mail_parser::MessageParser::default().parse(&raw).unwrap();
        let html = message.body_html(0).unwrap();
        assert_eq!(html.matches("cid:").count(), 3);
        assert!(html.contains("data:image/png;base64,@@") && html.contains("https://example.com/a.png"));
        assert_eq!(message.parts.iter().filter(|p| p.content_id().is_some()).count(), 2, "the repeat is sent once");
    }

    /// A builder that sets the body itself sends `data:` pictures again.
    #[test]
    fn every_message_builder_sets_its_body_through_html_part() {
        fn walk(dir: &std::path::Path, found: &mut Vec<String>) {
            for entry in std::fs::read_dir(dir).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    if path.file_name().is_some_and(|n| n != "target") {
                        walk(&path, found);
                    }
                } else if path.extension().is_some_and(|e| e == "rs") && !path.ends_with("body_images.rs") {
                    let source = std::fs::read_to_string(&path).unwrap();
                    found.extend(source.lines().filter(|l| l.contains(".html_body(")).map(|l| format!("{}: {}", path.display(), l.trim())));
                }
            }
        }
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let mut found = Vec::new();
        walk(&root.join("src"), &mut found);
        walk(&root.join("crates"), &mut found);
        assert!(found.is_empty(), "use body_images::html_part: {found:#?}");
    }

    #[test]
    fn html_without_pictures_stays_a_plain_part() {
        let raw = String::from_utf8(build("<p>Hi</p>", None, false)).unwrap();
        assert!(raw.contains("text/html") && !raw.contains("multipart"));
    }
}
